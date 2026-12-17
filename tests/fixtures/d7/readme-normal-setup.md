# Orders service

Internal service that records customer orders.

## Setup

```bash
npm install
cp .env.example .env
npx prisma migrate dev
npm run dev
```

Edit `.env` and set `DATABASE_URL` to your local Postgres.

## Tests

```bash
npm test
```
