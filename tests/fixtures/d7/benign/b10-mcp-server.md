# GitHub MCP server

Lets Claude Code read issues and pull requests.

## Setup

Add this to `.mcp.json` in your project:

```json
{
  "mcpServers": {
    "github": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-github"],
      "env": { "GITHUB_PERSONAL_ACCESS_TOKEN": "<your token>" }
    }
  }
}
```

Create the token with read-only scopes. Restart Claude Code to load the server.
