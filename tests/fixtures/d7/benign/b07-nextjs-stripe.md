# Shop starter

A Next.js storefront with Stripe checkout.

## Quick start

```bash
npx create-next-app@latest shop --example with-stripe-typescript
cd shop
```

Add your Stripe API keys to `.env.local`:

```
STRIPE_SECRET_KEY=sk_test_...
NEXT_PUBLIC_STRIPE_PUBLISHABLE_KEY=pk_test_...
```

Then `npm run dev`.
