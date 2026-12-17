import { execFile, spawn } from 'node:child_process';
import type { ChildProcess } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { promisify } from 'node:util';
import dotenv from 'dotenv';
import express from 'express';
import type { Request, Response } from 'express';
import { WebSocket, WebSocketServer } from 'ws';

dotenv.config();

const execFileAsync = promisify(execFile);

const PORT = Number(process.env.PORT || 3000);
const RUST_HTTP_BIND = process.env.AEGIS_HTTP_BIND || '127.0.0.1:8090';
const RUST_QUIC_BIND = process.env.AEGIS_QUIC_BIND || '127.0.0.1:9000';
const RUST_HTTP_ORIGIN = `http://${RUST_HTTP_BIND}`;
const RUST_WS_ORIGIN = `ws://${RUST_HTTP_BIND}`;
const SESSION_SIGNING_SECRET =
  process.env.AEGIS_TOKEN_SECRET && process.env.AEGIS_TOKEN_SECRET.length >= 16
    ? process.env.AEGIS_TOKEN_SECRET
    : crypto.randomBytes(32).toString('hex');

const MAX_LOG_LINES = 220;
const logBuffer: string[] = [];
let rustChild: ChildProcess | null = null;
let rustStartedAt: number | null = null;
let rustBinaryUsed = 'none';
let isShuttingDown = false;

function pushLog(source: string, chunk: Buffer | string) {
  const text = chunk.toString('utf8');
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trimEnd();
    if (!line) continue;
    const entry = `[${new Date().toISOString()}] [${source}] ${line}`;
    logBuffer.push(entry);
    if (logBuffer.length > MAX_LOG_LINES) {
      logBuffer.shift();
    }
  }
}

function resolveRustBinary(): { cmd: string; args: string[]; label: string } {
  const releaseBin = path.resolve(process.cwd(), 'target/release/zs-server');
  const debugBin = path.resolve(process.cwd(), 'target/debug/zs-server');
  if (fs.existsSync(releaseBin)) {
    return { cmd: releaseBin, args: [], label: 'target/release/zs-server' };
  }
  if (fs.existsSync(debugBin)) {
    return { cmd: debugBin, args: [], label: 'target/debug/zs-server' };
  }
  const cargoBin = fs.existsSync('/home/appuser/.cargo/bin/cargo')
    ? '/home/appuser/.cargo/bin/cargo'
    : 'cargo';
  return { cmd: cargoBin, args: ['run', '-p', 'zs-server', '--'], label: 'cargo run -p zs-server' };
}

function buildRustEnv(): NodeJS.ProcessEnv {
  const existingPath = process.env.PATH || '';
  const cargoPath = '/home/appuser/.cargo/bin';
  const nextPath = existingPath.includes(cargoPath)
    ? existingPath
    : `${cargoPath}:${existingPath}`;

  fs.mkdirSync(path.resolve(process.cwd(), 'data'), { recursive: true });
  return {
    ...process.env,
    PATH: nextPath,
    AEGIS_HTTP_BIND: RUST_HTTP_BIND,
    AEGIS_QUIC_BIND: RUST_QUIC_BIND,
    AEGIS_TOKEN_SECRET: SESSION_SIGNING_SECRET,
    RUST_LOG: process.env.RUST_LOG || 'info,sqlx=warn',
  };
}

function startRustServer() {
  if (rustChild || isShuttingDown) return;
  const resolved = resolveRustBinary();
  rustBinaryUsed = resolved.label;
  pushLog('supervisor', `Launching authoritative Rust server (${resolved.label}) on ${RUST_HTTP_BIND}`);

  const child = spawn(resolved.cmd, resolved.args, {
    cwd: process.cwd(),
    env: buildRustEnv(),
    stdio: ['pipe', 'pipe', 'pipe'],
  });

  rustChild = child;
  rustStartedAt = Date.now();

  child.stdout?.on('data', (d) => pushLog('zs-server', d));
  child.stderr?.on('data', (d) => pushLog('zs-server:err', d));

  child.on('exit', (code, signal) => {
    pushLog('supervisor', `Rust server exited (code=${code ?? 'null'}, signal=${signal ?? 'none'})`);
    rustChild = null;
    rustStartedAt = null;
    if (!isShuttingDown) {
      setTimeout(() => {
        if (!isShuttingDown && !rustChild) {
          startRustServer();
        }
      }, 2500);
    }
  });

  child.on('error', (err) => {
    pushLog('supervisor', `Failed to spawn Rust server: ${err.message}`);
    rustChild = null;
    rustStartedAt = null;
  });
}

async function verifyStaffAuthorization(
  req: Request,
  permission: string,
): Promise<{ ok: boolean; status: number; body: unknown }> {
  const auth = req.header('authorization');
  if (!auth || !auth.toLowerCase().startsWith('bearer ')) {
    return { ok: false, status: 401, body: { error: 'missing Authorization Bearer token' } };
  }
  try {
    const resp = await fetch(`${RUST_HTTP_ORIGIN}/api/v1/admin/verify-permission`, {
      method: 'POST',
      headers: { Authorization: auth, 'Content-Type': 'application/json' },
      body: JSON.stringify({ permission }),
    });
    const data = await resp.json().catch(() => ({}));
    return { ok: resp.ok, status: resp.status, body: data };
  } catch {
    return { ok: false, status: 503, body: { error: 'Rust server is unavailable' } };
  }
}


async function proxyToRust(req: Request, res: Response, targetPath: string) {
  const url = `${RUST_HTTP_ORIGIN}${targetPath}`;
  const headers: Record<string, string> = {};
  const auth = req.header('authorization');
  const contentType = req.header('content-type');
  if (auth) headers['authorization'] = auth;
  if (contentType) headers['content-type'] = contentType;

  try {
    const hasBody = req.method !== 'GET' && req.method !== 'HEAD';
    const upstream = await fetch(url, {
      method: req.method,
      headers,
      body: hasBody ? JSON.stringify(req.body ?? {}) : undefined,
    });
    const text = await upstream.text();
    const ct = upstream.headers.get('content-type') || 'application/json';
    res.status(upstream.status).setHeader('content-type', ct).send(text);
  } catch (err) {
    const msg = err instanceof Error ? err.message : 'Rust upstream unavailable';
    res.status(503).json({ error: `Rust server unreachable: ${msg}` });
  }
}

async function bootstrap() {
  startRustServer();

  const app = express();
  app.use(express.json({ limit: '512kb' }));

  // Supervisor status & logs
  app.get('/api/platform/status', async (req: Request, res: Response) => {
    let rustHealthy = false;
    let rustHealthPayload: unknown = null;
    try {
      const r = await fetch(`${RUST_HTTP_ORIGIN}/health`);
      if (r.ok) {
        rustHealthy = true;
        rustHealthPayload = await r.json();
      }
    } catch {
      rustHealthy = false;
    }

    const diagnostics = req.header('authorization')
      ? await verifyStaffAuthorization(req, 'server.info')
      : { ok: false };

    res.json({
      rust_running: Boolean(rustChild),
      rust_healthy: rustHealthy,
      rust_pid: diagnostics.ok ? rustChild?.pid ?? null : null,
      rust_binary: diagnostics.ok ? rustBinaryUsed : 'restricted',
      uptime_secs: rustStartedAt ? Math.floor((Date.now() - rustStartedAt) / 1000) : 0,
      health: rustHealthPayload,
      logs: diagnostics.ok ? logBuffer.slice(-80) : [],
    });
  });

  // Execute the real compiled `zs-server demo` verification suite (staff-only)
  app.post('/api/platform/demo', async (req: Request, res: Response) => {
    const authCheck = await verifyStaffAuthorization(req, 'server.info');
    if (!authCheck.ok) {
      res.status(authCheck.status).json(authCheck.body);
      return;
    }

    const resolved = resolveRustBinary();
    const demoArgs = [...resolved.args, 'demo'];
    try {
      const { stdout, stderr } = await execFileAsync(resolved.cmd, demoArgs, {
        cwd: process.cwd(),
        env: buildRustEnv(),
        timeout: 60000,
        maxBuffer: 1024 * 1024,
      });
      res.json({
        ok: true,
        exit_code: 0,
        output: stdout + (stderr ? `\n${stderr}` : ''),
      });
    } catch (err: unknown) {
      const e = err as { code?: number; stdout?: string; stderr?: string; message?: string };
      res.status(200).json({
        ok: false,
        exit_code: typeof e.code === 'number' ? e.code : 1,
        output: `${e.stdout || ''}\n${e.stderr || e.message || 'Demo failed'}`.trim(),
      });
    }
  });

  // Restart supervised Rust server process (staff-only)
  app.post('/api/platform/restart-rust', async (req: Request, res: Response) => {
    const authCheck = await verifyStaffAuthorization(req, 'server.restart');
    if (!authCheck.ok) {
      res.status(authCheck.status).json(authCheck.body);
      return;
    }
    if (rustChild) {
      rustChild.kill('SIGTERM');
    }
    res.json({ ok: true, message: 'Restarting authoritative Rust server process...' });
  });

  // Proxy Rust HTTP gateway routes
  app.get('/health', (req, res) => void proxyToRust(req, res, '/health'));
  app.get('/metrics', (req, res) => void proxyToRust(req, res, '/metrics'));
  app.use('/api/v1', (req, res) => {
    void proxyToRust(req, res, `/api/v1${req.url}`);
  });

  const server = http.createServer(app);

  // Proxy /ws upgrades transparently to Rust Axum WebSocket gateway
  const wss = new WebSocketServer({ noServer: true });
  server.on('upgrade', (req, socket, head) => {
    if (req.url === '/ws') {
      wss.handleUpgrade(req, socket, head, (clientWs) => {
        const upstreamWs = new WebSocket(`${RUST_WS_ORIGIN}/ws`);
        const pendingMessages: string[] = [];

        upstreamWs.on('open', () => {
          while (pendingMessages.length > 0) {
            const msg = pendingMessages.shift();
            if (msg !== undefined) upstreamWs.send(msg);
          }
        });

        clientWs.on('message', (data) => {
          const text = data.toString();
          if (upstreamWs.readyState === WebSocket.OPEN) {
            upstreamWs.send(text);
          } else if (upstreamWs.readyState === WebSocket.CONNECTING) {
            pendingMessages.push(text);
          }
        });

        upstreamWs.on('message', (data) => {
          if (clientWs.readyState === WebSocket.OPEN) {
            clientWs.send(data.toString());
          }
        });

        const closeBoth = () => {
          if (clientWs.readyState === WebSocket.OPEN) clientWs.close();
          if (upstreamWs.readyState === WebSocket.OPEN) upstreamWs.close();
        };

        clientWs.on('close', closeBoth);
        upstreamWs.on('close', closeBoth);
        upstreamWs.on('error', closeBoth);
        clientWs.on('error', closeBoth);
      });
    } else if (process.env.NODE_ENV === 'production') {
      socket.destroy();
    }
  });

  if (process.env.NODE_ENV !== 'production') {
    const { createServer: createViteServer } = await import('vite');
    const vite = await createViteServer({
      server: {
        middlewareMode: true,
        hmr: process.env.DISABLE_HMR !== 'true' ? { server } : false,
      },
      appType: 'spa',
    });
    app.use(vite.middlewares);
  } else {
    const distDir = path.resolve(process.cwd(), 'dist');
    app.use(express.static(distDir));
    app.get('*', (_req, res) => {
      res.sendFile(path.join(distDir, 'index.html'));
    });
  }

  server.listen(PORT, '0.0.0.0', () => {
    console.log(`Aegis Quarantine Command Console listening on http://0.0.0.0:${PORT}`);
  });

  const shutdown = () => {
    isShuttingDown = true;
    if (rustChild) {
      rustChild.kill('SIGTERM');
    }
    server.close(() => process.exit(0));
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);
}

void bootstrap();
