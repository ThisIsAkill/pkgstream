Prebuilt binaries for Linux x86_64 / PS5 firmware 14.42:

pkgmount
  Built from pkgmount/ (Rust FUSE virtual .pkg folder).
  SHA-256: see sha256sum below.

Blackwire-14.42.elf
  Built from blackwire/ (patched BlackwireSMB v0.3.0-beta.3 for 14.42,
  with 256 MB reader cache, 4 MiB coalesced SMB reads, 64 handles and
  case-insensitive manifest matching).
  Load with elfldr/Payload Manager; web UI on port 5918.
  SHA-256: see sha256sum below.
2c848376dda9124c1980fa48a547fc7b22b72b403f4d6d1238b9504db31b2d77  artifacts/pkgmount
1dbfa84dda7905673e55eac63ac8b79f13c1e238a91f553d3af94e17e3b7b660  artifacts/Blackwire-14.42.elf
