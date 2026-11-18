# Releases

corelane runs with administrator rights, so it matters that the programs you
install are the ones its makers built. This page describes what a release
consists of and how to check one.

## What comes with a release

Next to its files, every release has two small ones:

| File | What it is |
| ---- | ---------- |
| `corelane.manifest` | The version, and the size and SHA-256 of each file of the release. |
| `corelane.manifest.sig` | The signature of corelane's makers on the manifest. |

The signature covers the manifest and the manifest covers the files, so a
file that was changed, swapped for the one of another version, or cut short
does not pass.

## Checking a download with corelane

A corelane you already have checks a download. Put the files in one folder,
the manifest and its signature among them, and name the folder:

```console
> corelane verify Downloads\corelane
corelane.manifest in Downloads\corelane is signed by the makers of corelane. It is that of corelane 0.2.0:

  corelane.exe       800256 bytes  as signed
  corelane-tray.exe  633856 bytes  as signed

Every file of the release is here, and is the one the release names.
```

Nothing is changed and nothing in the folder is run. Files of the release
that are not in the folder are listed as `not here`; that is no fault as
long as one of them is there. The exit code is 0 when the manifest is signed
and every file that is there is the one the release names, and 1 otherwise.

The key the signature is checked with is built into corelane. A corelane
checks a download with the key it was built with, so use one you trust: the
one that is installed, not the one that was just downloaded.

## Checking a download without corelane

The first corelane you download has nothing to be checked by. PowerShell 7
can do it with the key from this page.

Whether the makers of corelane signed the manifest (`True` for a signature
that holds):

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

Whether a file is the one the manifest names: compare its line in the
manifest with

```powershell
(Get-FileHash corelane.exe -Algorithm SHA256).Hash.ToLower()
(Get-Item corelane.exe).Length
```

## The manifest

```text
corelane-release 1
version 0.2.0
file corelane.exe 800256 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
file corelane-tray.exe 633856 60303ae22b998861bce3b28f33eec1be758a213c86c93c076dbe9f558c11c752
```

- The first line names the form the manifest is written in. A corelane
  reads the form it knows and takes nothing from any other.
- `version` is three numbers.
- Each `file` line has a name, a size in bytes and a SHA-256 as 64 lowercase
  hexadecimal digits. A name consists of letters, digits, `.`, `_` and `-`,
  and is never a path. At most 16 files, none of them twice.
- Lines end with a line feed, with one space between the parts of a line and
  nothing else. There is one way to write a manifest, and anything that is
  not exactly that is refused, as is a manifest larger than 16 KiB.

## The signature

`corelane.manifest.sig` has one line for each signature: 128 lowercase
hexadecimal digits, which are the two numbers of an ECDSA signature on the
curve P-256, over the SHA-256 of the manifest byte for byte. A release
usually has one. It can have up to four, so that it can be signed with a new
key as well as the old one when the key is changed.

corelane takes a release when one of the signatures was made with a key it
has built in. The key releases are signed with today, as its two coordinates:

```text
a8e9ecdd3e3c78769abd1ce0370128f5f1a86a2c27d30475981b92a6356b12dd
319f9c28aaf17d64189a6c3efcedb04e786bc6a5db7513dec47e5686b6d1df59
```

corelane brings no cryptography of its own: the SHA-256 and the check of the
signature are done by Windows.

## What the signature does not do

It is not an Authenticode signature. Windows does not know the key, so
SmartScreen may still warn about a program it has not seen often, and the
properties of the files show no signer.
