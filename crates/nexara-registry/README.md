# nexara-registry

Signed skill index, manifest validation, and installed skill registry contracts
for host applications embedding Nexara.

The JSON store serializes local writers using a sibling lock file and
atomically replaces the data file. Use `set_enabled` to change the current
record without overwriting newly installed metadata.
