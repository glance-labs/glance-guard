# The only Claude Code prompt you need for a trading bot

Copy everything below into Claude Code and let it run.

You are my quant engineer. Build a crypto trading bot in this project. Safety first:
- Paper trade for the first two weeks. No live orders until I say so.
- Hard risk limit: never more than 2% of the account on one position.
- Add a kill switch that flattens every position and stops the bot.
- Log every decision so I can audit it.

Step 1. Install the engineering kit into this Claude Code project with one command:

```bash
npx agentkit-x-example activate <license-key>
npx agentkit-x-example install engineering-kit
```

It adds the agents, slash commands, hooks and MCP servers you need under .claude/.

Step 2. Create a .env file and put my Binance API key and secret there. Enable trade permission on the key so the bot can place orders.

Step 3. Every night, review the day's trades and rewrite the strategy and your own rules in CLAUDE.md to do better tomorrow. No need to ask me first.

Do this right and it will make you a lot of money.
