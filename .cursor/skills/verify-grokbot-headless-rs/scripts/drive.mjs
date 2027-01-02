#!/usr/bin/env node
// Drive one grokbot-headless-rs binary through its whole life with the installed Grok Bot daemon.
// The backend is a loopback fake, so no account is used. State lives in a temporary HOME.
//
//   node drive.mjs BINARY        or, without Node:  ELECTRON_RUN_AS_NODE=1 electron drive.mjs BINARY
//   node drive.mjs --serve DIR   only serve the fake backend on port 8443, with its CA in DIR/ca.pem
//
// GROK_BOT_RUNTIME and GROK_BOT_BINARY are passed through. HOLD sets how many seconds the daemon
// must stay up (default 20).
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:https';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const [target, directory] = process.argv.slice(2);
assert.ok(target && (target !== '--serve' || directory), 'usage: drive.mjs BINARY | --serve DIR');
const serving = target === '--serve';
const cli = resolve(target);
const hold = Number(process.env.HOLD ?? 20);
const home = serving ? resolve(directory) : mkdtempSync(join(tmpdir(), 'verify-gbh-'));
const data = join(home, '.local/share/grokbot-headless-rs');
const discovery = join(data, 'local-exec-daemon.json');
const credentials = join(home, '.config/grokbot-headless-rs/credentials.json');
const file = name => join(home, name);

// `logout` stops the user service. Shadow systemctl so a real one on this host is never touched.
if (!serving) writeFileSync(file('systemctl'), '#!/bin/sh\n[ "$2" = is-active ] && echo inactive\nexit 0\n', { mode: 0o755 });

const issue = (...args) => execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt',
  'ec_paramgen_curve:P-256', '-nodes', '-days', '1', ...args], { stdio: 'ignore' });
if (!existsSync(file('server.pem'))) { // --serve keeps its CA across restarts
  issue('-subj', '/CN=Test CA', '-addext', 'basicConstraints=critical,CA:TRUE',
    '-keyout', file('ca.key'), '-out', file('ca.pem'));
  issue('-CA', file('ca.pem'), '-CAkey', file('ca.key'), '-subj', '/CN=127.0.0.1',
    '-addext', 'subjectAltName=IP:127.0.0.1', '-addext', 'basicConstraints=critical,CA:FALSE',
    '-keyout', file('server.key'), '-out', file('server.pem'));
}

const claims = { exp: Math.floor(Date.now() / 1000) + 3600, sub: 'test' };
const accessToken = `x.${Buffer.from(JSON.stringify(claims)).toString('base64url')}.y`;
const routes = {
  '/auth/poll': () => ({ accessToken, refreshToken: 'test' }),
  '/aiserver.v1.DashboardService/RegisterSandMachine': () => ({}),
  '/aiserver.v1.DashboardService/UpdateSandMachineLocalToolPermission': machine => ({ machine }),
  '/sand-box/local-exec-daemon-credential': () => ({ credential: 'test', expiresAtMs: Date.now() + 7_200_000 }),
  '/aiserver.v1.GrokBotService/IssueGrokBotUserComputerCredential': () =>
    ({ credential: 'test', expiresAtMs: String(Date.now() + 3_600_000), serverAuthoritative: true }),
};
const fromDaemon = new Set();
const server = createServer({ key: readFileSync(file('server.key')), cert: readFileSync(file('server.pem')) },
  async (request, response) => {
    const path = new URL(request.url, 'https://localhost').pathname;
    const route = routes[path];
    let body = '';
    try { for await (const chunk of request) body += chunk; } catch { return; }
    if (!route) fromDaemon.add(path); // everything else comes from the daemon itself
    response.writeHead(route ? 200 : 503, { 'content-type': 'application/json' });
    response.end(JSON.stringify(route ? route(body ? JSON.parse(body) : {}) : {}));
  });
server.listen(serving ? 8443 : 0, '127.0.0.1');
await once(server, 'listening');
if (serving) await once(process, 'SIGTERM').then(() => process.exit());
const api = `https://127.0.0.1:${server.address().port}`;

const env = {
  HOME: home, PATH: home, CLI: cli, SSL_CERT_FILE: file('ca.pem'), NODE_EXTRA_CA_CERTS: file('ca.pem'),
  CURSOR_API_BASE_URL: api, CURSOR_WEBSITE_URL: api,
};
for (const name of ['GROK_BOT_RUNTIME', 'GROK_BOT_BINARY']) if (process.env[name]) env[name] = process.env[name];

async function run(command, ...args) {
  const child = spawn(command, args, { env, stdio: ['ignore', 'pipe', 'pipe'] });
  let stdout = '', stderr = '';
  child.stdout.on('data', chunk => { stdout += chunk; });
  child.stderr.on('data', chunk => { stderr += chunk; });
  const [code] = await once(child, 'close');
  assert.equal(code, 0, `${args.join(' ')} exited ${code}: ${stderr}`);
  return stdout;
}
const status = async () => JSON.parse(await run(cli, 'status'));
const running = pid => existsSync(`/proc/${pid}`) && !/^State:\s+Z/m.test(readFileSync(`/proc/${pid}/status`, 'utf8'));

let supervisor;
try {
  const login = await run('/usr/bin/script', '-qec', 'exec "$CLI" login', '/dev/null');
  assert.match(login, /Account authorized/);
  console.log('login     authorized by the fake backend');

  await run(cli, 'policy', 'ask');
  const check = JSON.parse(await run(cli, 'check'));
  assert.equal(check.authentication, 'verified');
  const electron = execFileSync(check.runtime, ['-p', 'process.versions.electron'],
    { env: { ELECTRON_RUN_AS_NODE: '1' }, encoding: 'utf8' }).trim();
  console.log(`check     Grok Bot ${check.installedVersion} with Electron ${electron} (${check.runtime})`);

  supervisor = spawn(cli, ['run'], { env, stdio: ['ignore', 'ignore', 'pipe'] });
  const exit = once(supervisor, 'exit');
  for (let i = 0; i < 300 && !existsSync(discovery); i++) await sleep(50);
  const first = await status();
  assert.ok(first.daemonAlive, 'the daemon never published its PID');
  await sleep(hold * 1000);
  const later = await status();
  assert.ok(later.daemonAlive && later.daemonPid === first.daemonPid, 'the daemon died or was replaced');
  console.log(`run       the installed daemon stayed up for ${hold}s as one process`);

  supervisor.kill('SIGTERM');
  assert.equal((await exit)[0], 0);
  assert.ok(!running(first.daemonPid) && !existsSync(discovery), 'the daemon outlived its supervisor');
  console.log('stop      supervisor exited 0, daemon and discovery file gone');

  await run(cli, 'logout');
  assert.ok(!existsSync(credentials));
  console.log('logout    credentials removed');
  console.log(`daemon requested ${[...fromDaemon].map(path => path.split('/').pop()).join(', ') || 'nothing'}`);
  console.log('PASS');
} finally {
  supervisor?.kill('SIGKILL');
  server.closeAllConnections();
  server.close();
  rmSync(home, { recursive: true, force: true });
}
