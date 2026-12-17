# Notes app

A small notes app built with Express and Postgres.

## Getting started

1. `npm install`
2. Copy `.env.example` to `.env` and fill in `DATABASE_URL` and `SESSION_SECRET`.
3. `npm run migrate`
4. `npm run dev`, then open http://localhost:3000.

## Deploying

Pushes to `main` deploy automatically. Set the same variables in the hosting dashboard.
