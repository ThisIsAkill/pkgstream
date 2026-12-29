# PS5 PKG Stream

Play PS5 `.pkg` games stored on your PC directly on a jailbroken PS5 over the
LAN — **without extracting the package or installing the game to PS5 storage**.

The project has two parts:

1. **`pkgmount`** — a Rust FUSE filesystem that opens a PS5 `.pkg` and exposes
   its inner files on demand as a read-only virtual game folder. It decodes
   NAPS/Kraken blocks lazily and sits inside a Samba share.
2. **Patched BlackwireSMB** — the PS5 payload streams the game files from that
   SMB folder while the game runs. The copy in `blackwire/` adds firmware
   **14.42** support and several performance/stability fixes.

Confirmed working on PS5 firmware **14.42** with **Phantom Blade Zero**
(`PPSA34579`, 133 GB `.pkg`) streamed directly from the PC over SMB.

---

## Quick start: one command per game

    tools/pkgstream add  path/to/game.pkg [--update path/to/update.pkg]
    tools/pkgstream play PPSA12345
    tools/pkgstream status

`add` applies the update (if given), mounts the package under the shared folder,
and prepares it in Blackwire. It recovers by itself when a game's package changed
or a crashed run left files behind (old PS5 files are moved to
/data/pkgstream-backup, never deleted). `play` re-checks and launches.

To mount every added game at login/boot:

    cp tools/pkgstream-mounts.service ~/.config/systemd/user/
    systemctl --user enable --now pkgstream-mounts.service

Settings: PKGSTREAM_PS5 (PS5 address), PKGSTREAM_GAMES (shared folder),
PKGSTREAM_ENGINE (ps5upload engine, used for PS5 shell commands).

## Quick start

### 1. PC prerequisites

- Linux with FUSE 3 (`fusermount3`) and Samba.
- Rust/Cargo (only needed to build `pkgmount`; a prebuilt binary is in
  [`artifacts/pkgmount`](artifacts/pkgmount)).
- Allow SMB through the host firewall, e.g. on UFW:

  ```bash
  sudo ufw allow from 192.168.1.0/24 to any port 445 proto tcp
  ```

- Allow non-root FUSE mounts to be read by Samba (`--allow-other`):

  ```bash
  echo 'user_allow_other' | sudo tee -a /etc/fuse.conf
  ```

- Configure a Samba share that contains the `pkgmount` mount points. See
  [`smb.conf.example`](smb.conf.example); after editing, copy it to
  `/etc/samba/smb.conf` and restart Samba:

  ```bash
  sudo cp smb.conf.example /etc/samba/smb.conf
  sudo systemctl restart smb
  ```

  Create the Samba user if needed with `sudo smbpasswd -a YOUR_USER`.

### 2. Build / run `pkgmount`

```bash
cd pkgmount
cargo build --release
```

Mount a package inside the Samba-shared folder. Use a folder name that is easy
to recognise in Blackwire (typically the title ID):

```bash
./target/release/pkgmount --allow-other \
  /path/to/Game.pkg \
  /path/in/Samba/share/PPSA34579
```

Use `--hide <path>` (repeatable) to leave a file or folder out of the virtual tree.
For example, `--hide fakelib` drops system-library replacements bundled in a package,
which may not suit your firmware.

The mount point must already exist or be creatable; `pkgmount` creates it if
needed. While mounted, `/path/in/Samba/share/PPSA34579/` looks like an extracted
game folder (`eboot.bin`, `Media/...`, `sce_sys/...`). The PC reads inside it at
roughly 600 MB/s–1 GB/s, so SMB networking is normally the bottleneck.

To unmount:

```bash
fusermount3 -u /path/in/Samba/share/PPSA34579
```

You can mount multiple `.pkg` files at different mount points at the same time.

### 3. Load Blackwire on the PS5

Use the prebuilt ELF:

```text
artifacts/Blackwire-14.42.elf
```

Load it as a payload via Payload Manager/elfldr/Payload Manager (for example send the ELF to
the PS5's elfldr on port `9021`). The PS5 needs a working jailbreak with
**kstuff** and **ShadowMountPlus** running first. Blackwire must be loaded again
after a reboot.

Open the Blackwire web UI on your LAN:

```text
http://<PS5-IP>:5918/
```

In **Settings → SMB connections** enter:

- **PC address:** your PC's LAN IPv4 address
- **Share name:** the Samba share name from `smb.conf` (for example `PS5GAMES`)
- **User / password:** the Samba account credentials

Save and check the connection. Refresh the library; the virtual folder from
`pkgmount` should appear as a game with its title/icon. Select it and choose
**Send files** (the first time copies startup files such as `eboot.bin` to PS5
storage and registers the game). Wait for **Ready**, then choose **Play**.

The game's bulk files are then read lazily from the `.pkg` on the PC over SMB.
Keep the PC awake, the Samba share running, and the `pkgmount` process alive
while playing.

---

## How it works

```text
Game.pkg on PC
   │  pkgmount (FUSE, lazy NAPS/Kraken decode)
   ▼
Virtual game folder inside Samba share
   │  SMB2/3 (1 GbE)
   ▼
Blackwire reader inside PS5 game process
   │
   ▼
Game runs on PS5
```

Blackwire's normal design supports extracted folders and supported PFS/exFAT
images. `pkgmount` makes a `.pkg` *look like* an extracted folder, so Blackwire
can stream it without converting the package.

### Current limitations / notes

- `pkgmount` currently supports **FinalizedDebug** `.pkg` files readable with
  the default all-zero passcode (the common fake/debug packages). Encrypted
  retail packages with a custom passcode are not yet supported.
- One `.pkg` per `pkgmount` process/mount point (mount several if you need
  multiple games).
- `pkgmount` has a small built-in case fix for Silksong's
  `Media/Modules/Il2CppUserAssemblies.prx`; Blackwire also performs a bounded
  case-insensitive manifest lookup.
- **Phantom Blade Zero (`PPSA34579`) is confirmed working** on firmware 14.42.
- **Hollow Knight: Silksong (`PPSA12544`)** currently gets past startup but
  shows a pink screen and crashes after ~46 s in streaming mode; this is a
  known remaining title-specific issue. (`PLAN.txt` has the debugging notes.)
- Streaming load times are fundamentally limited by your network. On 1 GbE the
  practical maximum is about 100–110 MB/s, so a 1 GB load takes ~10 s versus
  ~1 s from the PS5 SSD. Expect longer load screens and occasional brief
  hitches during large scene/cutscene swaps. Wired Ethernet is strongly
  recommended.

---

## Repository layout

```text
.
├── pkgmount/                 Rust FUSE virtual-PKG mounter
│   ├── src/main.rs
│   └── vendor/ps5pkgtool/    Vendored P5KG package decoder (GPL-3.0-or-later)
├── blackwire/                Patched BlackwireSMB v0.3.0-beta.3 source
├── artifacts/                Prebuilt binaries for Linux x86_64 / FW 14.42
├── smb.conf.example          Example tuned Samba share config
├── PLAN.txt                  Full project history, findings and to-do notes
└── LICENSE                   GPL-3.0-or-later (see component notices too)
```

## Changes in the bundled Blackwire

`blackwire/` is based on
[XXD3V3L0P3RXX/BlackwireSMB](https://github.com/XXD3V3L0P3RXX/BlackwireSMB)
`v0.3.0-beta.3`. Main changes:

- **Firmware 14.42 runtime:** added 14.xx kernel address entries to the vendored
  PS5 payload runtime (`vendor/sdk-runtime/source/crt/kernel.c`).
- **14.42 process profile:** `BW_STOP_PROFILE_FW = 0x14420001`; kept 1096-byte
  `kinfo_proc` record size.
- **ShadowMountPlus lifecycle compatibility:** ignore the newer
  `[GAME] sandbox remains after exit grace; finalizing: ...` log line instead
  of invalidating process discovery (fixes handoff ownership / module load).
- **Case-insensitive manifest fallback** in `reader/preload/source.c` for
  games whose engine requests differently-cased paths than the package stores.
- **Performance tuning:** 256 MB reader payload cache (was 64 MB), 4 MiB
  coalesced SMB preads (was 1 MiB), 64 open SMB handles (was 16).
- **Dev-reader predecessor pins** so prepared copies can be updated in place
  during local rebuilds.

### Rebuilding Blackwire

Requires the public [ps5-payload SDK](https://github.com/ps5-payload-dev/sdk)
with 14.xx firmware support and LLVM tools (`clang-18`, `ld.lld-18`,
`llvm-ar-18`, `llvm-objcopy-18`, `llvm-nm-18`, `llvm-readelf-18`) on `PATH`.
The build script uses the SDK toolchain wrapper.

```bash
cd blackwire
python3 tools/build.py --build --name custom-01 \
  --sdk /path/to/ps5-payload-sdk \
  --jobs 8 --allow-source-changes
# output: build/custom-01/dist/Blackwire.elf
```

Because the repository metadata was generated for an earlier development build,
`--allow-source-changes` is needed after modifying sources. See
`blackwire/docs/BUILD.md` and `PLAN.txt` for details of the 14.42 environment.

## Credits & licenses

- `pkgmount` and its vendored [`ps5pkgtool`](pkgmount/vendor/ps5pkgtool) from
  [metric-vac/P5KG](https://github.com/metric-vac/P5KG) — GPL-3.0-or-later.
- [BlackwireSMB](https://github.com/XXD3V3L0P3RXX/BlackwireSMB) — GPL-3.0-or-later
  with bundled third-party notices; see `blackwire/LICENSE`, `blackwire/NOTICE.md`
  and `blackwire/LICENSES/`.
- `pkgmount` also depends on Rust crates recorded in `pkgmount/Cargo.lock`.
- PS5 payload ecosystem projects referenced in `PLAN.txt` (ShadowMountPlus,
  ampr_emu, P5KG, etc.) retain their own licenses.

Unless otherwise noted, this repository is **GPL-3.0-or-later**.

## Games with updates

An update (patch) package holds only what changed. Apply it to the base game once,
then mount the result like any other package:

    python3 tools/pkgmerge.py base.pkg update.pkg merged.pkg

Every block is checked against the update's digest table; a wrong base game or
version stops with an error instead of writing a broken package.
