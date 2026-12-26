# Releases

`$ rparted v0.1.2`

this release makes queued deletions apply reliably when partition numbers shift and shows pending operations as a clear list.

features:
- pending queue and queue preview display each operation on its own line

fixes:
- queued delete resolves the target partition by original location, device path, or current number, so shifted partition numbers do not block apply
- queued operations apply in order against the refreshed device state

https://github.com/arozoid/rparted/compare/v0.1.1...v0.1.2

`$ rparted v0.1.1`

this release fixes partition creation for GPT and DOS partition tables, makes queued deletions resilient to partition number changes, and improves the partition list layout.

features:
- aligned partition details now use `ratl`'s selectable table element, with independently configured border sides and spacing
- GPT partition creation uses the partition name slot and defaults to `Partition` when no name is supplied

fixes:
- DOS-style `primary` is only passed to `parted` for DOS/DVH tables, avoiding the GPT filesystem-token error
- queued deletes match the selected partition by its original start and end, so preceding deletions cannot shift the target number
- queueing an action returns to the main layout, where the pending list and preview are already visible

https://github.com/arozoid/rparted/compare/v0.1.0...v0.1.1
