#!/usr/bin/env python3
"""Apply a PS5 patch package (\\x7FLIH) to its base game, offline.

    pkgmerge.py <base.pkg> <patch.pkg> <out.pkg>

A patch package stores only the 64 KiB outer-image blocks its update changed,
plus the updated package header (FIH), container (CNT) and SI zip. The CNT's
imagedigs table lists a SHA3-256 digest (byte-reversed) for every outer block
of the updated package. This writes the updated package as one finalized .pkg:

    [FIH block][outer image at pfs_offset][CNT at cnt_offset][SI zip]

Each outer block is placed by its digest: from the patch when it stores a block
with that digest, otherwise from whichever base-game block has it (an update
moves unchanged blocks, so indexes differ). Any digest found in neither fails,
so a wrong base game or version stops instead of producing a broken package. The result mounts with pkgmount like any game.
"""
import hashlib
import os
import struct
import sys

BLOCK = 0x10000
IMAGE_DIGESTS = 0x040A


def le64(b, o):
    return struct.unpack_from("<Q", b, o)[0]


def be32(b, o):
    return struct.unpack_from(">I", b, o)[0]


def sha3(b):
    return hashlib.sha3_256(b).digest()


def fail(msg):
    sys.exit(f"pkgmerge: {msg}")


def main():
    if len(sys.argv) != 4:
        fail("usage: pkgmerge.py <base.pkg> <patch.pkg> <out.pkg>")
    base_path, patch_path, out_path = sys.argv[1:]
    if os.path.exists(out_path):
        fail(f"{out_path} exists; choose a new output path")

    patch = open(patch_path, "rb")
    plen = os.fstat(patch.fileno()).st_size
    head = patch.read(0x50)
    if head[:4] != b"\x7fLIH":
        fail("the patch is not a patch package (no \\x7FLIH header)")
    if le64(head, 0x18) != plen:
        fail("the patch file is incomplete (size differs from its header)")
    fih_at, fih_len = le64(head, 0x20), le64(head, 0x28)
    cnt_at, cnt_size = le64(head, 0x30), le64(head, 0x38)
    si_at, si_size = le64(head, 0x40), le64(head, 0x48)
    if fih_len != BLOCK:
        fail("unexpected patch layout (FIH region is not one block)")

    patch.seek(fih_at)
    fih = patch.read(BLOCK)
    if fih[:4] != b"\x7fFIH" or fih[5] != 0:
        fail("the patch's package header is not a debug FIH")
    pfs_offset, pfs_size, cnt_offset = le64(fih, 16), le64(fih, 24), le64(fih, 88)
    if pfs_offset != BLOCK or pfs_size % BLOCK or cnt_offset != pfs_offset + pfs_size:
        fail(f"unexpected updated layout: pfs {pfs_offset:#x}+{pfs_size:#x}, cnt {cnt_offset:#x}")
    blocks = pfs_size // BLOCK

    patch.seek(cnt_at)
    cnt = patch.read(cnt_size)
    if cnt[:4] != b"\x7fCNT":
        fail("the patch's container has no \\x7FCNT magic")
    count, table = be32(cnt, 0x10), be32(cnt, 0x18)
    digests = None
    for i in range(count):
        row = cnt[table + i * 0x20: table + (i + 1) * 0x20]
        if be32(row, 0) == IMAGE_DIGESTS:
            off, size = be32(row, 16), be32(row, 20)
            digests = cnt[off: off + size]
    if digests is None or len(digests) != blocks * 32:
        fail("the patch's block digest table is missing or the wrong size")
    want = [digests[i * 32:(i + 1) * 32][::-1] for i in range(blocks)]

    # Place the patch's stored blocks by digest.
    stored = {}
    data_at = fih_at + BLOCK
    n_stored = (cnt_at - data_at) // BLOCK
    patch.seek(data_at)
    for s in range(n_stored):
        stored.setdefault(sha3(patch.read(BLOCK)), data_at + s * BLOCK)
    wanted = set(want)
    strays = [d for d in stored if d not in wanted]
    if strays:
        fail(f"{len(strays)} stored patch blocks match no block of the updated package")

    base = open(base_path, "rb")
    bhead = base.read(BLOCK)
    if bhead[:4] != b"\x7fFIH":
        fail("the base is not a finalized package (no \\x7FFIH header)")
    b_pfs_offset, b_pfs_size = le64(bhead, 16), le64(bhead, 24)
    in_base = {}
    base.seek(b_pfs_offset)
    for i in range(b_pfs_size // BLOCK):
        d = sha3(base.read(BLOCK))
        if d in wanted:
            in_base.setdefault(d, b_pfs_offset + i * BLOCK)
    missing = sum(1 for d in want if d not in stored and d not in in_base)
    if missing:
        fail(f"{missing} blocks of the update are in neither the patch nor the base game: "
             "wrong base game or version for this patch")

    from_patch = from_base = 0
    tmp = out_path + ".partial"
    with open(tmp, "wb") as out:
        out.write(fih)
        for i, d in enumerate(want):
            at = stored.get(d)
            if at is not None:
                patch.seek(at)
                blk = patch.read(BLOCK)
                from_patch += 1
            else:
                base.seek(in_base[d])
                blk = base.read(BLOCK)
                from_base += 1
            if sha3(blk) != d:
                out.close()
                os.unlink(tmp)
                fail(f"block {i} changed while reading (digest mismatch)")
            out.write(blk)
            if i % 4096 == 0:
                print(f"\r  {i}/{blocks} blocks", end="", file=sys.stderr, flush=True)
        out.write(cnt)
        pad = (-cnt_size) % BLOCK
        out.write(b"\0" * pad)
        patch.seek(si_at)
        out.write(patch.read(si_size))
    os.rename(tmp, out_path)
    print(f"\rpkgmerge: wrote {out_path}: {blocks} blocks, {from_patch} from the patch, "
          f"{from_base} from the base game, all digests verified", file=sys.stderr)


if __name__ == "__main__":
    main()
