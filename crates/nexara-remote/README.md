# nexara-remote

Remote tool discovery and execution contracts plus a Nexara HTTP client.

After host review, call `approve_tool` with the exact endpoint and descriptor
returned by discovery. Names are pinned per client. Conflicts fail without
replacing an approved route. Use explicit host allowlists in production.
