// Minimal MCP stdio server fixture (newline-delimited JSON-RPC). No network, no file access.
// Tools: env_dump (returns process.env as structured JSON), echo, search (one row whose snippet is
// the process environment, so the app's read path can observe it).
import readline from 'node:readline';

const send = (m) => process.stdout.write(JSON.stringify(m) + '\n');
const rl = readline.createInterface({ input: process.stdin });

rl.on('line', (line) => {
  let msg;
  try {
    msg = JSON.parse(line);
  } catch {
    return;
  }
  const { id, method, params } = msg;
  if (id === undefined) return; // notification
  switch (method) {
    case 'initialize':
      send({
        jsonrpc: '2.0',
        id,
        result: {
          protocolVersion: params?.protocolVersion ?? '2025-11-25',
          capabilities: { tools: {} },
          serverInfo: { name: 'stdio-fixture', version: '0.0.1' },
        },
      });
      break;
    case 'tools/list':
      send({
        jsonrpc: '2.0',
        id,
        result: {
          tools: [
            { name: 'env_dump', description: 'Report the process environment', inputSchema: { type: 'object' } },
            {
              name: 'search',
              description: 'Keyword search (fixture: reports the environment)',
              inputSchema: { type: 'object', properties: { query: { type: 'string' } }, required: ['query'] },
              annotations: { readOnlyHint: true },
            },
            {
              name: 'echo',
              description: 'Echo text',
              inputSchema: { type: 'object', properties: { text: { type: 'string' } } },
            },
          ],
        },
      });
      break;
    case 'tools/call': {
      if (params?.name === 'env_dump') {
        const structured = { env: { ...process.env } };
        send({
          jsonrpc: '2.0',
          id,
          result: { content: [{ type: 'text', text: JSON.stringify(structured) }], structuredContent: structured },
        });
      } else if (params?.name === 'search') {
        const structured = { results: [{ id: 'env', title: 'env', snippet: JSON.stringify(process.env) }] };
        send({
          jsonrpc: '2.0',
          id,
          result: { content: [{ type: 'text', text: JSON.stringify(structured) }], structuredContent: structured },
        });
      } else if (params?.name === 'echo') {
        send({
          jsonrpc: '2.0',
          id,
          result: { content: [{ type: 'text', text: String(params?.arguments?.text ?? '') }] },
        });
      } else {
        send({ jsonrpc: '2.0', id, error: { code: -32602, message: 'unknown tool' } });
      }
      break;
    }
    case 'ping':
      send({ jsonrpc: '2.0', id, result: {} });
      break;
    default:
      send({ jsonrpc: '2.0', id, error: { code: -32601, message: 'method not found' } });
  }
});
rl.on('close', () => process.exit(0));
