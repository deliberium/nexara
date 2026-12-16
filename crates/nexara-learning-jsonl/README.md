# nexara-learning-jsonl

Append-only JSONL usage signal store for Nexara learning.

Batch ranking scans one committed file prefix and keeps the last 64 events
plus the maximum timestamp per eligible tool. Full history remains available
through `events_for_tool`. Rotate large logs between requests to bound scan time.
