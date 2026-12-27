# Releases

corelane runs with administrator rights, so it matters that the programs you
install are the ones its makers built. This page says how to update, what a
release consists of, how to check one, and how one is made.

## Updating

corelane does not update itself. The first line of its menu in the notification area says which version you have, and so does `& "$env:ProgramFiles\corelane\corelane.exe" --version`. To move to a newer one:

1. **Download** the zip of the [latest release](https://github.com/Couiz/corelane/releases/latest), `corelane.manifest` and `corelane.manifest.sig` into a new folder on a local disk, with nothing else in it, and open PowerShell there.
2. **Check** it with the corelane that is installed, which is the one you already trust:

   ```powershell
   & "$env:ProgramFiles\corelane\corelane.exe" verify .
   ```

   The zip must be listed as `as signed`. The two programs are listed as `not here when looked for`: they are in the zip. The last line must be `The folder holds nothing else.` corelane 0.1.0 does not look at that, and ends with `Whatever else is in the folder was not looked at.` Look yourself then: `Get-ChildItem -Force` must list those three files and nothing more. [Checking a download with corelane](#checking-a-download-with-corelane) shows the whole output, and [what it says](#what-else-is-in-the-folder) when the folder holds more.
3. **Install.** Unzip into another new folder, open PowerShell as administrator, under your own account, in that folder, and run:

   ```powershell
   .\corelane install
   ```

   This copies the new programs, asks the running corelane to leave, which puts everything back, puts both new programs in place of the old ones and asks for the new corelane to start. Stop a `corelane run` in a terminal with Ctrl+C first.

Your configuration is not touched. If `install` says that an older program goes when Windows is next started, there is nothing for you to do; if it says that Windows did not take that order, delete the file it names later. If it stops part of the way, it says what is in place: put right what it complains of and run it again. [Commands](commands.md#installing-and-updating) has the detail.

## What comes with a release

| File | What it is |
| ---- | ---------- |
| `corelane.exe`, `corelane-tray.exe` | The two programs. |
| `corelane-<version>-windows-x64.zip` | An archive that holds the two programs, the licences and `NOTICE.txt`, which credits work by others. |
| `corelane.manifest` | The version, and the size and SHA-256 of each of the files above. |
| `corelane.manifest.sig` | The signature of corelane's makers on the manifest. |

The signature covers the manifest and the manifest covers the files, so a
file that was changed, swapped for the one of another version, or cut short
does not pass.

## Checking a download with corelane

Put the files in a folder of their own, the manifest and its signature among
them, and name the folder to a corelane you already have:

```console
> corelane verify Downloads\corelane
corelane.manifest in Downloads\corelane is signed by the makers of corelane. It is that of corelane 0.1.0:

  corelane.exe                    809472 bytes  as signed
  corelane-tray.exe               632832 bytes  as signed
  corelane-0.1.0-windows-x64.zip  761432 bytes  as signed

Every file of the release is here, and is the one the release names.
The folder holds nothing else.
```

- A corelane checks with the key it was built with, so use one you trust:
  the one that is installed, not the one that was just downloaded.
- Nothing is changed and nothing in the folder is run.
- Only the files the manifest names are opened and compared. One that is not
  in the folder is listed as `not here when looked for`; that is no fault as
  long as one of them is there.
- What is said holds for each file as it was when it was looked at. A file
  that was read cannot be changed while corelane looks at the rest; one that
  was not there may have been put there since.
- The signature says who made a release, not how new it is. An older release
  passes like any other; one that is older than the corelane that checks it
  gets a line that says so. Whether there is a newer release than both,
  corelane cannot tell: it does not go to the network.

### What else is in the folder

A program is not alone in its folder. Windows can make it load what lies
beside it: a library by a name the program asks for, or what a folder such as
`corelane.exe.local` holds. A `corelane.exe` that is as signed can so be made
to run something that is not, with the rights it was started with. So
`corelane verify` also asks the folder for the names of everything in it, and
says what the release does not name:

```console
Every file of the release is here, and is the one the release names.

The folder also holds 2 things that the release does not name:

  "bcrypt.dll"
  "corelane.exe.local"

Windows can make a program load what lies beside it, so a program that is started from this folder may run something that was not checked. Keep the files of the release in a folder that holds nothing else, and check again.
```

Do what it says before you start a program from the folder: move the files
of the release to a new folder, or take everything else out, and check
again. What comes out of the archive counts too, if it is unpacked where it
was checked. The line `The folder holds nothing else.` is printed only when
that is so.

- Everything the release does not name is reported alike: a file, a folder
  or a link, whatever it is called. corelane does not sort them into
  dangerous and harmless, because which names Windows acts on is not for a
  list to keep up with.
- Something counts as the release's only if it is what was checked. Windows
  mostly takes `CORELANE.EXE` for `corelane.exe`, and then it is that file
  that is compared. A folder can be made to tell the two apart and to hold
  both: the one that was not compared is reported. So is a second name, a
  hard link, for a file that was compared. What has a name of the release
  and could not be opened is reported as `not checked`, and is listed here
  as well unless it has exactly that name, letter case included.
- Only names are read. Nothing the release does not name is opened, and no
  link is followed. So the list does not show what is in a folder that is
  listed or behind a link, what was put into the folder after it was listed,
  the other streams of a file, such as the one Windows adds to say where a
  download came from, or a short name such as `CORELA~1.EXE` that a file
  answers to besides its own. A short name leads to a file that is reported
  by its own name, or to a file of the release, which is as signed by
  whatever name it is reached; a program is started from the stream that was
  compared, and a library is not found in another.
- The folder may hold any number of things. Up to 1000 are counted and the
  first 10 are named, in the order Windows lists them; the report says when
  there are more than it named or counted.
- The names are someone else's words. Each is written between quotation
  marks on a line of its own, with every character that is not a printable
  character of ASCII as its number, `<U+202E>` for example, so that a name
  cannot act on the terminal or pass for what corelane says. A name in
  another script therefore shows as numbers. `<`, `"` and a space at either
  end of a name are written as numbers too, and a name longer than 64
  characters as shown ends in `<...>`.
- If the folder cannot be listed, the report says so, with the same advice.

| Exit code | Meaning |
| --------- | ------- |
| 0 | The manifest is signed, at least one file the release names was read and is that file, and each of the others either is too or was not there when it was looked for. This answers for the files the release names and for nothing else: what else the folder holds is warned about in the report and does not change the exit code. |
| 1 | Any failure. A file that could not be opened or read counts like a file that is another, and so does a report that could not be written, to a program that stopped reading for example. |
| 2 | The command line could not be understood. |

The folder must be on a hard disk of this machine, or on a drive that Windows
treats as one, such as a memory stick. A network drive is not gone to, nor an
optical disc, nor a drive letter that stands for a folder, and neither the
folder nor one on the way to it may be a link: corelane does not go where it
would have to trust what it has yet to check. Copy a download that is
anywhere else, in a folder that a cloud service keeps for example, to an
ordinary folder on a local disk and check it there.

## Checking a download without corelane

The first corelane you download has nothing to be checked by. PowerShell 7.1
or later can do it with the key from this page.

First, whether the makers of corelane signed the manifest: `True` is printed
for a signature that holds. This checks the signature and nothing else: not
the form of the two files, which corelane is strict about.

```powershell
$key = [System.Security.Cryptography.ECDsa]::Create([System.Security.Cryptography.ECParameters]@{
    Curve = [System.Security.Cryptography.ECCurve+NamedCurves]::nistP256
    Q     = [System.Security.Cryptography.ECPoint]@{
        X = [Convert]::FromHexString('a8e9ecdd3e3c78769abd1ce0370128f5f1a86a2c27d30475981b92a6356b12dd')
        Y = [Convert]::FromHexString('319f9c28aaf17d64189a6c3efcedb04e786bc6a5db7513dec47e5686b6d1df59')
    }
})
$manifest = [IO.File]::ReadAllBytes((Resolve-Path corelane.manifest))
Get-Content corelane.manifest.sig | ForEach-Object {
    $key.VerifyData($manifest, [Convert]::FromHexString($_), [System.Security.Cryptography.HashAlgorithmName]::SHA256)
}
```

Then, whether each file is the one the manifest names. This prints the
manifest, and under it the name, the size and the SHA-256 of both programs:
each of those lines must be the `file` line of that program, without the
word `file`. Check both, because `corelane install` installs both. The
manifest is shown from the bytes whose signature was just checked, not read
from the folder again, where it could be another by now.

```powershell
[Text.Encoding]::ASCII.GetString($manifest)
Get-Item corelane.exe, corelane-tray.exe | ForEach-Object {
    '{0} {1} {2}' -f $_.Name, $_.Length, (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLower()
}
```

Neither step looks at [what else is in the folder](#what-else-is-in-the-folder).
Before you start a program from it, see that it holds nothing but the files
of the release: `Get-ChildItem -Force` lists them, hidden ones included.

## The manifest

```text
corelane-release 1
version 0.1.0
file corelane.exe 809472 a233a169f16fa2939fa900e41bd5c9bfe31020399c01308ea0d99dbd09d14dbb
file corelane-tray.exe 632832 7b9369ddd7cbd81f6982eaec1ce4b253b24b76c3f5d05238db5a0720eab75668
file corelane-0.1.0-windows-x64.zip 761432 338d7d2a8407c2b1a5a5593bce1462e4d1d48a3a94af3a30af384acae2e0867c
```

- The first line names the form the manifest is written in. A corelane
  reads the form it knows and takes nothing from any other.
- `version` is three numbers with dots between them, each at most
  4294967295.
- Each `file` line has a name, a size in bytes and a SHA-256 as 64 lowercase
  hexadecimal digits. At least one file and at most 16, none of them twice,
  however its name is capitalised.
- A name is at most 64 characters: the letters `a` to `z` in either case,
  digits, `.`, `_` and `-`. It begins with a letter or a digit and does not
  end with a dot, so it is never a path. It is not a name Windows keeps for
  a device, such as `NUL` or `COM1`, with or without something after a dot.
- A size is at most 256 MiB.
- Numbers are written in decimal digits, with no zero in front of others.
- Lines end with a line feed, with one space between the parts of a line and
  nothing else. There is one way to write a manifest, and anything that is
  not exactly that is refused, as is a manifest larger than 16 KiB.

## The signature

`corelane.manifest.sig` has one line for each signature, each ended by a
line feed: 128 lowercase hexadecimal digits, which are the two numbers of an
ECDSA signature on the curve P-256, over the SHA-256 of the manifest byte
for byte. A release usually has one. It can have up to four, so that it can
be signed with a new key as well as the old one when the key is changed.

corelane takes a release when one of the signatures was made with a key it
has built in. The key releases are signed with today, as its two coordinates:

```text
a8e9ecdd3e3c78769abd1ce0370128f5f1a86a2c27d30475981b92a6356b12dd
319f9c28aaf17d64189a6c3efcedb04e786bc6a5db7513dec47e5686b6d1df59
```

corelane brings no cryptography of its own: the SHA-256 and the check of the
signature are done by Windows.

## What the signature does not say

- It is not an Authenticode signature. Windows does not know the key, so
  SmartScreen may still warn about a program it has not seen often, and the
  properties of the files show no signer.
- It says that the manifest was signed with the release key, and no more.
  That a signed release came out of the workflow below, on a commit of
  `main`, rests on how the key is kept: it is given only to what runs on
  `main`, where that workflow is the one that asks for it.
- What is signed is what the build produced. The signature cannot say that
  nothing went wrong inside the build, in a dependency for example.

## How a release is made

One workflow on GitHub Actions
([`release.yml`](../.github/workflows/release.yml)) makes every release. A
maintainer starts it by hand on `main`. No maintainer's machine is involved,
and nobody signs by hand.

1. **Version.** The one the packages have on `main`, where changes arrive
   through pull requests whose checks have passed. A version is released
   once.
2. **Build.** On a runner GitHub provides for that one job, from the locked
   dependencies, with the paths of that machine taken out.
3. **Sign.** A second job puts the two programs, the licences and `NOTICE.txt`,
   as they are in the sources, into the archive, writes the manifest and
   signs it. It runs nothing that was built. The key is a secret of a GitHub environment
   that is given to `main` only, so a branch or a tag that brings a workflow
   of its own does not get it, and it is at hand for the one step that signs.
   The jobs after this one take what it hands on, which is the whole release,
   and nothing else.
4. **Verify.** A third job, which has neither the key nor the right to change
   anything, has the `corelane.exe` that was just built check the release.
   This shows that the key built into that program is the one that signed. It
   is the program's own word: it does not show that the build can be trusted,
   and it says nothing of a corelane that was built with another key.
5. **Publish.** The last job checks the files once more against the signed
   manifest and the key, without running any of them. It then makes the tag,
   on the commit that was built and only if there is none, and publishes the
   files listed [above](#what-comes-with-a-release). Tags of releases can be
   neither moved nor deleted.

### Finishing a run that stopped

A run that could not finish publishing is finished by running it again:
all the jobs of the same run, which keeps its commit, or the workflow anew
while `main` is still at that commit. Running only the job that failed
works for a day, which is how long GitHub keeps what the earlier jobs
handed on; all the jobs make it again. A tag that the run made is in order
as long as it is a plain tag on the commit that was built. Two things a
maintainer may have to do by hand first:

- A run that was stopped while it published may have left a draft of the
  release. If the next run says that it found one, it names it; that draft
  is deleted, and the run started again.
- If `main` has moved on since the run began, by a change to a workflow
  for example, GitHub may not let the run make the tag for the older
  commit. A maintainer then makes it, a plain tag `vX.Y.Z` on the commit
  the run built, and runs the same run again.
