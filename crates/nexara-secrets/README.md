# nexara-secrets

Sync and async secret-store contracts plus local memory and encrypted file
implementations for host applications embedding Nexara.

The encrypted store uses a sibling lock file and atomic replacement on local
filesystems. Reserve separate paths for the key, data and lock files. A missing
key for existing data is an error. Restore the original key from a backup.
