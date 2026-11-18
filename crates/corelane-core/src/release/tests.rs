use super::*;

/// The public key of RFC 6979, appendix A.2.5. Its other half is printed
/// there too, so it protects nothing; it is here to sign what the tests
/// read.
pub(super) const TEST_KEY: PublicKey = PublicKey::from_hex(
    "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6\
     7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299",
);

/// A manifest, and the signature the test key made on it. The two files
/// it names hold the words `first` and `second`.
pub(super) const MANIFEST: &str = "\
corelane-release 1
version 1.4.0
file corelane.exe 5 a7937b64b8caa58f03721bb6bacf5c78cb235febe0e70b1b84cd99541461a08e
file corelane-tray.exe 6 16367aacb67a4a017c8da8ab95682ccb390863780f7114dda0a0e0c55644c7c4
";
pub(super) const SIGNATURE: &str = "c89f4932766d6b520eddfde6e1cb8539e2f12d2363fe0482fd571b6776d64133\
                         48c94abb3c45cac39d60da7e17814758ae170dceb394dccc7d054cad3f7aa3ee";

fn digest(digits: &str) -> [u8; 32] {
    unhex(digits.as_bytes()).unwrap()
}

#[test]
fn a_manifest_is_read() {
    let manifest = Manifest::parse(MANIFEST).unwrap();
    assert_eq!(
        manifest,
        Manifest {
            version: Version {
                major: 1,
                minor: 4,
                patch: 0
            },
            files: vec![
                Entry {
                    name: "corelane.exe".to_owned(),
                    size: 5,
                    sha256: digest(
                        "a7937b64b8caa58f03721bb6bacf5c78cb235febe0e70b1b84cd99541461a08e"
                    ),
                },
                Entry {
                    name: "corelane-tray.exe".to_owned(),
                    size: 6,
                    sha256: digest(
                        "16367aacb67a4a017c8da8ab95682ccb390863780f7114dda0a0e0c55644c7c4"
                    ),
                },
            ],
        }
    );
    assert_eq!(manifest.file("CoreLane.EXE"), manifest.files.first());
    assert_eq!(manifest.file("corelane"), None);
}

/// A SHA-256 for the lines that need one.
const HASH: &str = "a7937b64b8caa58f03721bb6bacf5c78cb235febe0e70b1b84cd99541461a08e";

/// Reads a manifest of version 1.4.0 with these lines after the version.
fn with(lines: &[&str]) -> Result<Manifest, FormatError> {
    let mut text = String::from("corelane-release 1\nversion 1.4.0\n");
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    Manifest::parse(&text)
}

/// A line that names a file.
fn file(rest: &str) -> String {
    format!("file {rest}")
}

/// A line that names a file as it should.
fn good() -> String {
    file(&format!("a.exe 5 {HASH}"))
}

#[test]
fn what_is_not_exactly_a_manifest_is_not_read() {
    let good = good();
    assert_eq!(with(&[&good]).unwrap().files.len(), 1);

    // Something else altogether, and a manifest of another form.
    for text in [
        "",
        "\n",
        "hello\n",
        "corelane-release\n",
        " corelane-release 1\n",
    ] {
        assert_eq!(
            Manifest::parse(text),
            Err(FormatError::NotAManifest),
            "{text:?}"
        );
    }
    for text in [
        "corelane-release 2\nversion 1.4.0\n",
        "corelane-release 1 \n",
        "corelane-release 01\n",
    ] {
        assert_eq!(
            Manifest::parse(text),
            Err(FormatError::OtherForm),
            "{text:?}"
        );
    }
    // A text that ends in the middle of a line.
    assert_eq!(
        Manifest::parse(MANIFEST.trim_end()),
        Err(FormatError::Line(4))
    );
    assert_eq!(
        Manifest::parse("corelane-release 1"),
        Err(FormatError::Line(1))
    );
    assert_eq!(Manifest::parse("hello"), Err(FormatError::NotAManifest));

    // The version.
    for version in [
        "version 1.4",
        "version 1.4.0.0",
        "version 01.4.0",
        "version 1.4.0 ",
        "version  1.4.0",
        "version v1.4.0",
        "version 1.4.0-rc1",
        "version 1.4.4294967296",
        "version +1.4.0",
        "version 1..0",
        "Version 1.4.0",
        "",
        "file a.exe 5 x",
    ] {
        let text = format!("corelane-release 1\n{version}\n{good}\n");
        assert_eq!(
            Manifest::parse(&text),
            Err(FormatError::Line(2)),
            "{version:?}"
        );
    }
    assert_eq!(
        Manifest::parse("corelane-release 1\n"),
        Err(FormatError::Line(2))
    );
}

#[test]
fn the_files_of_a_manifest_are_written_the_one_way_there_is() {
    let good = good();

    // At least one.
    assert_eq!(with(&[]), Err(FormatError::Line(3)));
    let upper = HASH.to_uppercase();
    let large = MAX_FILE_BYTES + 1;
    let long = "a".repeat(MAX_NAME_CHARS + 1);
    for rest in [
        format!("a.exe 5 {HASH} "),
        format!("a.exe  5 {HASH}"),
        format!("a.exe 5 {HASH} more"),
        format!("a.exe 5 {upper}"),
        format!("a.exe 5 {}", &HASH[2..]),
        format!("a.exe 5 {HASH}00"),
        format!("a.exe 05 {HASH}"),
        format!("a.exe -5 {HASH}"),
        format!("a.exe {large} {HASH}"),
        format!("a.exe 99999999999999999999 {HASH}"),
        format!("a.exe {HASH}"),
        format!(" 5 {HASH}"),
        format!(".exe 5 {HASH}"),
        format!("a. 5 {HASH}"),
        format!("-a.exe 5 {HASH}"),
        format!("{long} 5 {HASH}"),
        format!("b/a.exe 5 {HASH}"),
        format!("b\\a.exe 5 {HASH}"),
        format!("..\\a.exe 5 {HASH}"),
        format!("c:a.exe 5 {HASH}"),
        format!("a.exe:b 5 {HASH}"),
        format!("a\u{17c}.exe 5 {HASH}"),
        format!("a\t.exe 5 {HASH}"),
    ] {
        assert_eq!(
            with(&[&good, &file(&rest)]),
            Err(FormatError::Line(4)),
            "{rest:?}"
        );
    }
    for line in [
        "",
        "files a.exe 5 x",
        "File a.exe 5 x",
        "version 1.4.0",
        "# a note",
        "\r",
    ] {
        assert_eq!(with(&[&good, line]), Err(FormatError::Line(4)), "{line:?}");
    }
    assert_eq!(
        Manifest::parse(&MANIFEST.replace('\n', "\r\n")),
        Err(FormatError::OtherForm)
    );
    let largest = file(&format!("b.exe {MAX_FILE_BYTES} {HASH}"));
    assert_eq!(with(&[&good, &largest]).unwrap().files.len(), 2);

    // No file twice, however it is spelled.
    let again = file(&format!("A.EXE 6 {HASH}"));
    assert_eq!(with(&[&good, &again]), Err(FormatError::Repeated(4)));

    // No more files than a release can have.
    let many: Vec<String> = (0..=MAX_FILES)
        .map(|n| file(&format!("f{n} 5 {HASH}")))
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(with(&many[..MAX_FILES]).unwrap().files.len(), MAX_FILES);
    assert_eq!(with(&many), Err(FormatError::TooManyFiles));
}

#[test]
fn versions_are_ordered_by_their_numbers() {
    let version = |text: &str| Version::parse(text).unwrap();
    assert!(version("0.9.9") < version("0.10.0"));
    assert!(version("0.10.0") < version("1.0.0"));
    assert!(version("1.0.9") < version("1.1.0"));
    assert!(version("1.1.0") < version("1.1.1"));
    assert_eq!(version("4294967295.0.7").to_string(), "4294967295.0.7");
    assert_eq!(version("0.0.4294967295").patch, u32::MAX);
    assert_eq!(Version::parse("4294967296.0.0"), None);
}

#[test]
fn this_corelane_knows_its_own_version() {
    assert_eq!(Version::THIS.to_string(), crate::VERSION);
    assert_eq!(Version::parse(crate::VERSION), Some(Version::THIS));
}

#[test]
fn the_key_is_the_same_wherever_it_is_written() {
    // The programs go by `KEYS`. The same key is written out in two other
    // places, each coordinate where that coordinate belongs.
    assert_eq!(KEYS.len(), 1, "say in the two texts which key is which");
    let key = hex(&KEYS[0].0);
    let (x, y) = key.split_at(64);

    // The page that tells people how to check a download by hand: in the
    // commands it gives them, and where it shows the key, in that order.
    let guide = include_str!("../../../../docs/releases.md");
    for written in [
        format!("X = [Convert]::FromHexString('{x}')\n"),
        format!("Y = [Convert]::FromHexString('{y}')\n"),
        format!("```text\n{x}\n{y}\n```\n"),
    ] {
        assert_eq!(guide.matches(&written).count(), 1, "{written}");
    }
    // The workflow that checks a release before it publishes it.
    let workflow = include_str!("../../../../.github/workflows/release.yml");
    for written in [
        format!("  RELEASE_KEY_X: {x}\n"),
        format!("  RELEASE_KEY_Y: {y}\n"),
    ] {
        assert_eq!(workflow.matches(&written).count(), 1, "{written}");
    }
    // And no other number that could be taken for a coordinate: every run
    // of 64 hexadecimal digits in the two texts is one of these two, or a
    // SHA-256 in a line that names a file.
    for (name, text) in [("the guide", guide), ("the workflow", workflow)] {
        for line in text.lines().filter(|line| !line.starts_with("file ")) {
            let mut digits = 0;
            for (at, character) in line.char_indices().chain([(line.len(), ' ')]) {
                if character.is_ascii_hexdigit() {
                    digits += 1;
                    continue;
                }
                if digits == 64 {
                    let run = &line[at - 64..at];
                    assert!([x, y].contains(&run), "{name}: {line}");
                }
                digits = 0;
            }
        }
    }
}

#[test]
fn signatures_are_read_one_to_a_line() {
    let one = format!("{SIGNATURE}\n");
    assert_eq!(signatures(one.as_bytes()).unwrap().len(), 1);
    assert_eq!(
        signatures(one.repeat(MAX_SIGNATURES).as_bytes())
            .unwrap()
            .len(),
        MAX_SIGNATURES
    );
    assert_eq!(MAX_SIGNATURES_BYTES, one.len() * MAX_SIGNATURES);
    for text in [
        String::new(),
        "\n".to_owned(),
        SIGNATURE.to_owned(),
        format!("{SIGNATURE}\r\n"),
        format!("{SIGNATURE}\n\n"),
        format!(" {SIGNATURE}\n"),
        format!("{}\n", SIGNATURE.to_uppercase()),
        format!("{}\n", &SIGNATURE[2..]),
        format!("{SIGNATURE}00\n"),
        one.repeat(MAX_SIGNATURES + 1),
    ] {
        assert_eq!(signatures(text.as_bytes()), None, "{text:?}");
    }
    // More than there may be is not read to find that out: of this, not
    // one line is a signature, which only the first check does not see.
    let long = "x".repeat(MAX_SIGNATURES_BYTES + 1);
    assert_eq!(signatures(long.as_bytes()), None);
}

#[test]
fn a_file_of_a_release_has_a_plain_name() {
    for name in ["corelane.exe", "corelane-0.1.0-x64.zip", "A_b.c", "7z"] {
        assert!(is_name(name), "{name}");
    }
    for name in [
        "", ".", "..", "a/b", "a\\b", "a:b", "a b", "a.", "_a", "a*", "a?", "\u{e9}",
    ] {
        assert!(!is_name(name), "{name}");
    }
    // Letters of other alphabets, of every length a device name has: told
    // apart from one without being cut where no letter ends.
    for name in [
        "ab\u{e9}",
        "\u{e9}ab",
        "a\u{e9}",
        "com\u{b9}",
        "\u{17c}\u{17c}",
        "abc\u{e9}",
    ] {
        assert!(!is_name(name), "{name}");
        let line = format!("file {name} 5 {HASH}");
        assert_eq!(with(&[&line]), Err(FormatError::Line(3)), "{name}");
    }
    // The names Windows keeps for devices, whatever follows a dot.
    for name in [
        "con", "CON", "nul", "NUL.txt", "prn.exe", "Aux", "com1", "COM9.zip", "lpt0", "Lpt5.a.b",
    ] {
        assert!(!is_name(name), "{name}");
    }
    for name in [
        "console.exe",
        "null",
        "com",
        "com10",
        "comx",
        "lpt",
        "a.con",
        "nul-1.exe",
    ] {
        assert!(is_name(name), "{name}");
    }
}

#[cfg(windows)]
mod on_windows {
    use super::*;

    /// A reader, and how many bytes were taken from it.
    struct Counted<R>(R, u64);

    impl<R: Read> Read for Counted<R> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let read = self.0.read(buffer)?;
            self.1 += read as u64;
            Ok(read)
        }
    }

    /// Gives its bytes one at a time, and is interrupted before each.
    struct Slow(&'static [u8], bool);

    impl Read for Slow {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            let Some((first, rest)) = self.0.split_first() else {
                return Ok(0);
            };
            buffer[0] = *first;
            self.0 = rest;
            Ok(1)
        }
    }

    /// Something that cannot be read.
    struct Broken;

    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }
    }

    fn signed(signature: &str) -> Vec<u8> {
        format!("{signature}\n").into_bytes()
    }

    #[test]
    fn a_sha_256_is_what_the_standard_says() {
        // FIPS 180-2, appendix B.1, and the SHA-256 of nothing.
        assert_eq!(
            windows::sha256(b"abc").unwrap(),
            digest("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(
            windows::sha256(b"").unwrap(),
            digest("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        // In pieces it is the same.
        let mut hasher = windows::Hasher::new().unwrap();
        hasher.update(b"a").unwrap();
        hasher.update(b"").unwrap();
        hasher.update(b"bc").unwrap();
        assert_eq!(hasher.finish().unwrap(), windows::sha256(b"abc").unwrap());
    }

    #[test]
    fn a_signature_holds_for_its_key_and_what_was_signed_and_nothing_else() {
        // RFC 6979, appendix A.2.5: the signature on "sample".
        let sample = windows::sha256(b"sample").unwrap();
        let signature: [u8; 64] = unhex(
            b"efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716\
              f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8",
        )
        .unwrap();
        assert_eq!(windows::holds(&TEST_KEY, &sample, &signature), Ok(true));

        // Something else that was signed, another key, and a signature
        // with any one bit changed.
        let other = windows::sha256(b"simple").unwrap();
        assert_eq!(windows::holds(&TEST_KEY, &other, &signature), Ok(false));
        assert_eq!(windows::holds(&KEYS[0], &sample, &signature), Ok(false));
        for bit in 0..signature.len() * 8 {
            let mut changed = signature;
            changed[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(
                windows::holds(&TEST_KEY, &sample, &changed),
                Ok(false),
                "bit {bit}"
            );
        }
        // Numbers that cannot be a signature are one that does not hold,
        // not something Windows could not tell.
        for filler in [0x00, 0xff] {
            let nothing = [filler; 64];
            assert_eq!(windows::holds(&TEST_KEY, &sample, &nothing), Ok(false));
        }
    }

    #[test]
    fn every_key_of_this_corelane_is_one_windows_takes() {
        assert_ne!(KEYS, []);
        for key in KEYS {
            assert_eq!(
                windows::holds(key, &[0; 32], &[1; 64]),
                Ok(false),
                "{key:?}"
            );
            // The key the tests sign with must never be among them: its
            // other half is public.
            assert_ne!(*key, TEST_KEY);
        }
        // A point that is not on the curve is not a key, and Windows says
        // so instead of checking with it.
        let mut off = TEST_KEY;
        off.0[63] ^= 1;
        assert!(windows::holds(&off, &[0; 32], &[1; 64]).is_err());
    }

    #[test]
    fn a_manifest_is_taken_when_a_key_signed_it() {
        let manifest = verified(MANIFEST.as_bytes(), &signed(SIGNATURE), &[TEST_KEY]).unwrap();
        assert_eq!(manifest, Manifest::parse(MANIFEST).unwrap());

        // Among other keys and other signatures, in any place.
        let stranger = "11".repeat(64);
        let both = format!("{stranger}\n{SIGNATURE}\n").into_bytes();
        assert!(verified(MANIFEST.as_bytes(), &both, &[KEYS[0], TEST_KEY]).is_ok());
        let both = format!("{SIGNATURE}\n{stranger}\n").into_bytes();
        assert!(verified(MANIFEST.as_bytes(), &both, &[TEST_KEY, KEYS[0]]).is_ok());
    }

    #[test]
    fn a_manifest_nobody_signed_is_not_taken() {
        let refused = |manifest: &str, signatures: &[u8], keys: &[PublicKey]| {
            verified(manifest.as_bytes(), signatures, keys).unwrap_err()
        };
        let signature = signed(SIGNATURE);

        // The keys of this corelane did not sign what the test key did.
        assert_eq!(refused(MANIFEST, &signature, KEYS), Refused::NotSigned);
        assert_eq!(refused(MANIFEST, &signature, &[]), Refused::NotSigned);
        // One byte of the manifest changed: a newer version, a larger
        // file, one more line.
        for changed in [
            MANIFEST.replace("1.4.0", "1.4.1"),
            MANIFEST.replace(" 5 ", " 6 "),
            format!("{MANIFEST}\n"),
            MANIFEST.replace("corelane.exe", "corelane.exx"),
        ] {
            assert_eq!(
                refused(&changed, &signature, &[TEST_KEY]),
                Refused::NotSigned,
                "{changed}"
            );
        }
        // No signatures to go by.
        assert_eq!(refused(MANIFEST, b"", &[TEST_KEY]), Refused::NoSignatures);
        assert_eq!(
            refused(MANIFEST, SIGNATURE.as_bytes(), &[TEST_KEY]),
            Refused::NoSignatures
        );
        // Something that is not a manifest is not read to find that out:
        // it is not signed, and that is all that is said of it.
        assert_eq!(
            refused("hello\n", &signature, &[TEST_KEY]),
            Refused::NotSigned
        );
        let large = "x".repeat(MAX_MANIFEST_BYTES + 1);
        assert_eq!(refused(&large, &signature, &[TEST_KEY]), Refused::TooLarge);
    }

    #[test]
    fn a_file_is_compared_with_what_the_manifest_says_of_it() {
        let manifest = Manifest::parse(MANIFEST).unwrap();
        let first = manifest.file("corelane.exe").unwrap();
        assert_eq!(first.compare(&mut &b"first"[..]).unwrap(), Ok(()));
        assert_eq!(
            first.compare(&mut &b"firsT"[..]).unwrap(),
            Err(Differs::Contents)
        );
        assert_eq!(
            first.compare(&mut &b"firs"[..]).unwrap(),
            Err(Differs::Size)
        );
        assert_eq!(
            first.compare(&mut &b"first!"[..]).unwrap(),
            Err(Differs::Size)
        );
        assert_eq!(first.compare(&mut &b""[..]).unwrap(), Err(Differs::Size));

        // A file that goes on for ever is given up on as soon as it is
        // longer than the manifest says.
        let mut endless = Counted(std::io::repeat(b'f'), 0);
        assert_eq!(first.compare(&mut endless).unwrap(), Err(Differs::Size));
        // One byte more than it should have, and not one after that.
        assert_eq!(endless.1, first.size + 1);
        // And no more of one that is as it should be.
        let mut exact = Counted(&b"first and what follows"[..], 0);
        assert_eq!(first.compare(&mut exact).unwrap(), Err(Differs::Size));
        assert_eq!(exact.1, first.size + 1);

        // A reader that gives a byte at a time, and is interrupted.
        let mut slow = Slow(b"first", false);
        assert_eq!(first.compare(&mut slow).unwrap(), Ok(()));

        // What a read fails with is passed on.
        assert_eq!(
            first.compare(&mut Broken).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );

        // A file in many pieces is the same file.
        let large = vec![7_u8; 200_000];
        let entry = Entry {
            name: "large".to_owned(),
            size: 200_000,
            sha256: windows::sha256(&large).unwrap(),
        };
        assert_eq!(entry.compare(&mut &large[..]).unwrap(), Ok(()));
    }
}
