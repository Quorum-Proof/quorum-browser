# Verify a release

Get the archive for your platform, SHA256SUMS and SHA256SUMS.sig from the same release. Use the project certificate from a trusted copy of the source. Its SHA-256 fingerprint in DER format is

```text
9D:1B:1C:39:B6:A9:4D:57:65:27:34:96:A6:22:E5:12:07:7C:9D:F4:0F:26:7E:B2:59:EF:06:08:9E:95:B2:FE
```

From the repository root with the downloaded files in the current directory, run

```sh
openssl x509 -in app/assets/publisher.crt -noout -fingerprint -sha256
openssl x509 -in app/assets/publisher.crt -pubkey -noout > publisher-public.pem
openssl dgst -sha256 -verify publisher-public.pem -signature SHA256SUMS.sig SHA256SUMS
```

Require `Verified OK` and compare your archive's digest with the matching line in SHA256SUMS. On Mac or Linux use `shasum -a 256` followed by the exact file name. On Windows use `Get-FileHash -Algorithm SHA256` followed by the file name in PowerShell. Stop if the values differ.

The manifest is signed by QuorumProof with a project-issued certificate. It establishes integrity relative to a known key. The Mac app has a separate local signing identity without Apple notarization. Windows does not have a publicly trusted publisher certificate for this preview. Never change system trust settings to install it.
