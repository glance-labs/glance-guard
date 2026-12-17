# Analytics stack

Runs Postgres, Metabase and the ingestion worker.

## Setup

```bash
cp .env.example .env
# set POSTGRES_PASSWORD and METABASE_SECRET_KEY in .env
docker compose up -d
```

Metabase is on http://localhost:3001. The worker reads the same `.env`.
