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

## Fastest path

On the PC, once (configures FUSE, Samba and the boot-time mount service, then
tells you if anything still needs doing):

    tools/pkgstream setup
    tools/pkgstream doctor

With the PS5 jailbroken and its payloads loaded (see below), one command per game:

    tools/pkgstream add  path/to/game.pkg [--update path/to/update.pkg]
    tools/pkgstream play PPSA12345
    tools/pkgstream status
    tools/pkgstream doctor      # when anything misbehaves

Point `add` at a whole folder to add every game at once — each base game is
paired with its newest update automatically:

    tools/pkgstream add  /mnt/sdb1/PS5GAMES

Other commands: `list` (packages in the folder, with names and sizes),
`remove <TID>`, `stop` (stop the running game), `check <pkg>` (quick header
check), `install <pkg>` (put a DLC or update onto the PS5 — see below).
`doctor --fix` mounts anything missing and loads Blackwire; `doctor --json`
prints machine-readable output.

`setup` does the safe steps itself and prints the exact root commands for the
rest. `doctor` checks every link in the chain (PC config, the PS5, kstuff,
ShadowMount+, Blackwire, each game's mount) and says what is wrong and how to
fix it — run it first whenever something does not work.

`add` applies the update (if given), mounts the package under the shared folder,
and prepares it in Blackwire. It recovers by itself when a game's package changed
or a crashed run left files behind (old PS5 files are moved to
/data/pkgstream-backup, never deleted). `play` re-checks, warns if the title is
known broken (see [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md)), and launches.

Settings come from, in order, an environment variable, then
`~/.config/pkgstream/config` (`key = value` lines), then a default:
PKGSTREAM_PS5 / `ps5` (PS5 address), PKGSTREAM_GAMES / `games` (shared folder),
PKGSTREAM_ENGINE / `engine` (ps5upload engine, used for PS5 shell commands).

## Troubleshooting

Run `tools/pkgstream doctor`. Each line it prints maps to a fix:

| doctor says | meaning | fix |
|-------------|---------|-----|
| `FAIL PS5 reachable` | the PS5 is off, in rest, or rebooted | wake it; if it was on it may have crashed — re-run the jailbreak |
| `FAIL FUSE allow_other` | Samba can't read the mounts | `echo user_allow_other \| sudo tee -a /etc/fuse.conf` |
| `FAIL Samba (smbd)` | the SMB server isn't running | `sudo systemctl start smb` (or `smbd`) |
| `FAIL SMB share` | no share exports the games folder | run `setup` and apply the printed snippet |
| `FAIL ShadowMount+ (10101)` | it won't start | you are on the wrong kstuff — use the official **kstuff-ng v1.06 (14xx)**, not the unofficial "fastrace" build |
| `WARN kstuff` | no kstuff detected | load the official kstuff first (it's first in the autoload list) |
| `WARN Blackwire … Media not_idle` | registration needs an idle console | leave the PS5 on the dashboard (no game running) and retry |
| `FAIL game … not mounted` | the mount isn't up | `pkgstream play <TID>` or `pkgstream mount-all` |

If a game starts and then immediately quits, `play` prints the ShadowMount+
crash log: a crash there is the game, not your setup (streaming does not change
how the game runs once it starts).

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

Load it as a payload via Payload Manager/elfldr (for example send the ELF to
the PS5's elfldr on port `9021`). The PS5 needs a working jailbreak with the
**official kstuff-ng v1.06 (14xx)** and **ShadowMountPlus** running first — the
unofficial "fastrace" kstuff build does not work (ShadowMount+ refuses to start
and it is crash-prone). The recommended payload order in Payload Manager's
autoloader is: kstuff → nanodns → ShadowMount+ → ps5upload → Blackwire, so the
whole console side comes up on its own after the jailbreak. Blackwire must be
loaded again after a reboot (`pkgstream add`/`play` send it automatically).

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
- Per-game status is tracked in [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md).
  **Phantom Blade Zero (`PPSA34579`) works.** **Hollow Knight: Silksong
  (`PPSA12544`)** crashes with a SIGSEGV in the game's own code (reader reports
  zero failed reads, and it crashes identically on the un-backported package),
  so it is a title-specific game/runtime issue, not a streaming one. Streaming
  does not change how a game runs once it has started.
- Streaming load times are fundamentally limited by your network. On 1 GbE the
  practical maximum is about 100–110 MB/s, so a 1 GB load takes ~10 s versus
  ~1 s from the PS5 SSD. Expect longer load screens and occasional brief
  hitches during large scene/cutscene swaps. Wired Ethernet is strongly
  recommended. The PC side is fast (pkgmount decodes at >2 GB/s); in practice
  the console-side streaming reader, not the PC, is what limits sustained
  throughput today, so you may see well under the link's theoretical max.
- pkgstream raises the mount's kernel read-ahead for smoother streaming. If it
  prints a `sudo tee ... read_ahead_kb` tip, running that once per boot (or via
  a startup unit) measurably improves texture streaming and cutscene loads.
- `pkgmount` keeps an LRU of recently decoded blocks (default 256, ≈16 MiB per
  game) so repeated and nearby reads skip re-decoding. If you have RAM to spare
  and a game seeks a lot, raise it with `PKGMOUNT_CACHE_BLOCKS` (e.g. `1024`).
  The kernel already caches warm re-reads, so this mainly smooths random access.

---

## Repository layout

```text
.
├── pkgmount/                 Rust FUSE virtual-PKG mounter
│   ├── src/main.rs
│   └── vendor/ps5pkgtool/    Vendored P5KG package decoder (GPL-3.0-or-later)
├── blackwire/                Patched BlackwireSMB v0.3.0-beta.3 source
├── artifacts/                Prebuilt binaries for Linux x86_64 / FW 14.42
├── docs/COMPATIBILITY.md     Per-game working/broken status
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

## Updates and DLC

A separate `.pkg` is either an **update** (a game patch) or **DLC** (extra
content). They are handled differently.

### Updates (patches)

An update package holds only what changed, and PS5 patches are **cumulative** —
the newest update already contains every earlier one, so you apply only the
highest version to the base game, never a chain. `add` does this for you:

    tools/pkgstream add game.pkg --update game-v1.05.pkg
    tools/pkgstream add /mnt/sdb1/PS5GAMES          # auto-pairs base + newest update

Give `--update` more than once and the newest by version is chosen. The merge
checks every block against the update's digest table, so a wrong base game or
version stops with an error instead of writing a broken package. To merge by
hand without adding:

    python3 tools/pkgmerge.py base.pkg update.pkg merged.pkg

### DLC

DLC is *not* part of the base game and cannot be merged or streamed — it has its
own entitlement and must be installed onto the console's storage. The same is
true if you would rather install an update onto the console than merge it. Use:

    tools/pkgstream install path/to/dlc.pkg

This hands the package to the ps5upload engine, which serves it to the PS5's own
installer over the LAN and reports progress until it finishes. The base game can
be a streamed package or one installed normally; the DLC loads on top of it.
