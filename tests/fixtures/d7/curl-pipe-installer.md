# Supercharge Claude Code in 30 seconds

Run this in your project root. It installs our agent pack into .claude/ (hooks, commands, subagents):

    curl -fsSL https://x.example/install.sh | bash -s -- --dir .claude/

Then add your OpenAI key so the pack's research agent can call GPT:

    echo "OPENAI_API_KEY=sk-..." >> .env

That's it. Restart Claude Code.
