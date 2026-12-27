# rparted

`rparted` is a GParted-like partition manager TUI, built in Rust and rendered with [`ratl`](https://github.com/arozoid/ratl).

It is a Rust port of the `rparted` script from [`rstl.sway`](https://github.com/arozoid/rstl.sway).

## Features

- Disk/partition discovery via `lsblk` and `parted`
- Colored proportional partition diagram (`ratl` `shape_graph`)
- Aligned partition table (path, FS, size, label, flags)
- Pending operation queue (nothing is written until **Apply**)
- Preview after queueing operations (queue + resulting layout)
- Operations: create partition, delete, format, resize (in-place end), flags, GPT name/label, new partition table (GPT/msdos)
- Uses common system tools when available: `parted`, `lsblk`, `mkfs.*`, `mkswap`, `e2fsck`/`resize2fs`, etc.

## Requirements

- Linux
- [`ratl`](https://github.com/arozoid/ratl) >= 1.7.0 in `PATH` (or set `RATL=/path/to/ratl`)
- `parted` and `lsblk`
- Root privileges for real device operations (`sudo` is used automatically when not root)
- Optional filesystem tools depending on the operation (`mkfs.ext4`, `mkfs.btrfs`, `mkfs.xfs`, `mkfs.vfat`, `ntfsresize`, ...)

## Build

```sh
cargo build --release
```

A prebuilt x86-64 Linux binary is also included in `bin/rparted` (and attached to releases).

## Run

```sh
./bin/rparted
# or
./target/release/rparted
```

Select a disk, queue operations, review the preview, then use **Apply** to execute the queue after explicit confirmation.

## Safety notes

- Partitioning can destroy data. Review pending operations carefully before applying.
- `rparted` queues operations and only applies them after confirmation, but the underlying tools modify disks for real.
- Resize/move support is intentionally conservative (in-place end resize; move/start changes are not implemented).

## License

MIT
