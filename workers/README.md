# workers/

Go batch workers. Each worker is a small, single-purpose service.

| Worker | Purpose | Milestone |
|---|---|---|
| `gmail/` | Gmail OAuth ingest | M3 |
| `wa-import/` | WhatsApp chat export parser (server-side coordination; parsing itself runs on-device) | M3 |
| `photo/` | Photo EXIF + scene tagging coordinator | M3 |
| `scheduler/` | Emergent (not cron) nudge scheduler | M4 |
| `embedder/` | Batched embedding generation | M2 |
| `cost-aggregator/` | Per-cohort cost metrics aggregator | M0/M1 |

## Rules

- **No LLM SDKs here.** Call into `core/router/` via gRPC.
- **No outbound messaging here.** Outreach is `core/outreach/` only.
- Workers are stateless; state lives in Postgres/Redis.
- Each worker ships with unit + integration tests.

## Layout (when populated)

```
workers/
├── go.mod
├── go.sum
├── gmail/
│   ├── main.go
│   └── internal/...
└── ...
```
