// The server and fake Electron process use Node built-ins only. Every command
// runs with an isolated home, a fake systemctl and an explicit environment.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import {
  copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync,
  statSync, symlinkSync, writeFileSync,
} from 'node:fs';
import { createServer } from 'node:https';
import { hostname, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const cli = process.argv[2];
const home = mkdtempSync(join(tmpdir(), 'headless-'));
const app = join(home, 'Grok Bot', 'grok-bot');
const archive = join(dirname(app), 'resources', 'app.asar');
const script = join(archive, 'dist', 'local-exec-daemon', 'main.cjs');
const config = join(home, '.config', 'grokbot-headless-rs');
const root = join(home, '.local', 'share', 'grokbot-headless-rs');
const credentials = join(config, 'credentials.json');
const machine = join(config, 'machine.json');
const settings = join(root, 'settings.json');
const descriptor = join(root, 'local-exec-daemon-credential.json');
const discovery = join(root, 'local-exec-daemon.json');
const heartbeat = join(root, 'local-exec-supervisor.json');
const json = path => JSON.parse(readFileSync(path, 'utf8'));
const mode = path => statSync(path).mode & 0o777;
const sha256 = text => createHash('sha256').update(text);
const jwt = exp => 'fixture-access.' + Buffer.from(JSON.stringify({ exp, sub: 'test' })).toString('base64url') + '.sig';
const fresh = jwt(Math.floor(Date.now() / 1000) + 3600);

const calls = [];
const requests = method => calls.filter(call => call.method === method);
let failNextMint = false;
let unsupportedProtocol = false;
let lifetime = 3_600_000;
async function backend(req, res) {
  const url = new URL(req.url, 'https://127.0.0.1');
  let raw = '';
  try {
    for await (const part of req) raw += part;
  } catch (error) {
    if (req.aborted) return; // one failed mint can cancel the other
    throw error;
  }
  const body = raw && JSON.parse(raw);
  const method = url.pathname.split('/').pop();
  const call = { method, headers: req.headers, query: url.searchParams, body };
  calls.push(call);
  function reply(status, value) {
    res.writeHead(status, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify(value));
  }

  switch (req.method + ' ' + url.pathname) {
    case 'GET /auth/poll':
      if (requests(method).length === 1) return reply(404, {});
      return reply(200, { accessToken: jwt(1), refreshToken: 'fixture-refresh', selectedTeamId: 42 });
    case 'POST /oauth/token':
      return reply(200, { access_token: fresh, refresh_token: 'fixture-rotated' });
    case 'POST /aiserver.v1.DashboardService/RegisterSandMachine':
      return reply(200, {});
    case 'POST /aiserver.v1.DashboardService/UpdateSandMachineLocalToolPermission':
      // Simulate an organization that restricts 'always' to 'ask'.
      return reply(200, { machine: {
        ...body, localToolPermission: body.localToolPermission === 'always' ? 'ask' : body.localToolPermission,
      } });
    case 'POST /sand-box/local-exec-daemon-credential':
      if (unsupportedProtocol) return reply(404, { message: 'fixture-error ' + req.headers.authorization });
      if (failNextMint) {
        failNextMint = false;
        return reply(503, { message: 'fixture-error ' + req.headers.authorization });
      }
      return reply(200, { credential: 'fixture-daemon', expiresAtMs: Date.now() + 7_200_000 });
    case 'POST /aiserver.v1.GrokBotService/IssueGrokBotUserComputerCredential':
      call.expiry = Date.now() + lifetime;
      return reply(200, {
        credential: 'fixture-computer', expiresAtMs: String(call.expiry), serverAuthoritative: true,
      });
    default:
      return reply(400, {});
  }
}

async function waitFor(probe, name, timeout = 12_000) {
  const deadline = Date.now() + timeout;
  do {
    const value = probe();
    if (value) return value;
    await sleep(50);
  } while (Date.now() < deadline);
  throw new Error('timed out waiting for ' + name);
}

function noSecrets(text) {
  assert.ok(!/fixture-|Bearer |authorization:|loginDeepControl|verifier=/i.test(text),
    'command exposed sensitive output');
}

async function exercise(api, cert) {
  // Keep the real systemctl unreachable even if the shim cannot execute.
  const env = {
    HOME: home, PATH: home, CLI: cli, SSL_CERT_FILE: cert,
    GROK_BOT_BINARY: app, GROK_BOT_DAEMON_SCRIPT: script,
    CURSOR_API_BASE_URL: api, CURSOR_WEBSITE_URL: api,
    DISPLAY: ':99', WAYLAND_DISPLAY: 'wayland-test',
  };

  function start(args, tty = false) {
    // Give only interactive login a terminal. Discard the typescript.
    const child = spawn(tty ? '/usr/bin/script' : cli, tty ? ['-qec', 'exec "$CLI" login', '/dev/null'] : args,
      { env, detached: true, stdio: ['ignore', 'pipe', 'pipe'], timeout: 45_000, killSignal: 'SIGKILL' });
    let stdout = '', stderr = '';
    child.stdout.on('data', chunk => { stdout += chunk; });
    child.stderr.on('data', chunk => { stderr += chunk; });
    const exit = once(child, 'close').then(([code]) => ({ code, stdout, stderr }));
    return { child, exit };
  }
  async function run(args, { fail = false, tty = false } = {}) {
    const { code, stdout, stderr } = await start(args, tty).exit;
    noSecrets(stderr);
    noSecrets(tty ? stdout.replace(/https:\/\/\S+/, '') : stdout);
    assert.ok(code !== null && (code !== 0) === fail, args.join(' ') + ' unexpected exit ' + code);
    return stdout;
  }

  const local = JSON.parse(await run(['check', '--local']));
  assert.equal(local.compatible, true);
  assert.equal(local.installedVersion, '0.30.0');
  assert.equal(local.testedVersion, true);
  assert.equal(local.authentication, 'skipped');
  assert.equal(local.daemonEntryPoint, 'verified');
  assert.equal(JSON.parse(await run(['status'])).localToolPermission, 'ask');
  await run(['login'], { fail: true }); // no one-time links in redirected output
  assert.equal(calls.length, 0);

  const output = await run(['login'], { tty: true });
  const link = new URL(output.match(/https:\/\/\S+/)[0]);
  assert.ok(link.origin === api && link.pathname === '/loginDeepControl');
  assert.equal(link.searchParams.get('mode'), 'login');
  assert.equal(link.searchParams.get('redirectTarget'), 'sand');
  assert.equal(link.searchParams.get('supportsSelectedTeamLogin'), 'true');
  const polls = requests('poll');
  assert.equal(polls.length, 2);
  for (const { query } of polls) {
    assert.ok(query.get('uuid') === link.searchParams.get('uuid'));
    assert.ok(sha256(query.get('verifier')).digest('base64url') === link.searchParams.get('challenge'));
  }
  assert.equal(mode(config), 0o700);
  assert.equal(mode(credentials), 0o600);

  // A development override must not send a stored session to another backend.
  env.CURSOR_API_BASE_URL = api + '/other-backend';
  await run(['check'], { fail: true });
  assert.equal(calls.length, polls.length);
  env.CURSOR_API_BASE_URL = api;

  await run(['policy', 'never']);
  assert.equal(mode(root), 0o700);
  assert.ok(json(credentials).accessToken === fresh && json(credentials).refreshToken === 'fixture-rotated');
  assert.equal(requests('token').length, 1);
  const refresh = requests('token')[0].body;
  assert.ok(refresh.grant_type === 'refresh_token' && refresh.refresh_token === 'fixture-refresh');
  assert.equal(refresh.client_id, 'KbZUR41cY7W6zRSdpSUJ7I7mLYBKOCmB');
  const { machineId, label } = json(machine);
  assert.equal(label, hostname());
  assert.deepEqual(calls.slice(-2).map(call => call.method),
    ['RegisterSandMachine', 'UpdateSandMachineLocalToolPermission']);
  assert.deepEqual(calls.at(-2).body, { label, localToolPermission: 'never' });
  assert.deepEqual(calls.at(-1).body, { machineId, localToolPermission: 'never' });
  await run(['policy', 'always'], { fail: true });
  assert.equal(json(settings).localToolPermission, 'never');

  assert.equal(JSON.parse(await run(['check'])).authentication, 'verified');
  assert.equal(mode(descriptor), 0o600);
  const { headers } = requests('local-exec-daemon-credential')[0];
  assert.ok(headers.authorization === 'Bearer ' + fresh);
  assert.equal(headers['x-cursor-team-id'], '42');
  assert.equal(headers['x-cursor-client-version'], '0.30.0');
  assert.equal(headers['x-cursor-client-type'], 'sand');
  assert.ok(headers['x-cursor-checksum'].endsWith(machineId));
  assert.equal(headers['x-ghost-mode'], 'true');
  assert.equal(headers['x-sand-box-namespace'], 'prod');
  assert.ok(headers['x-request-id']);
  const computer = requests('IssueGrokBotUserComputerCredential')[0];
  assert.equal(computer.headers['connect-protocol-version'], '1');
  assert.deepEqual(computer.body, { machineId });
  const saved = json(descriptor);
  assert.ok(saved.credential === 'fixture-daemon' && saved.userComputer.credential === 'fixture-computer');
  assert.equal(saved.backendUrl, api);
  assert.equal(saved.userComputer.machineId, machineId);
  assert.equal(saved.userComputer.accountScope, sha256('test').digest('hex'));
  assert.equal(saved.userComputer.expiresAtMs, computer.expiry);
  assert.equal(saved.userComputer.serverAuthoritative, true);
  failNextMint = true;
  await run(['check'], { fail: true });
  assert.equal(json(descriptor).userComputer.expiresAtMs, computer.expiry);

  lifetime = 5_000;
  const supervisor = start(['run']);
  try {
    const daemon = await waitFor(() => existsSync(discovery) && json(discovery), 'Node IPC bootstrap');
    lifetime = 16_000;
    assert.deepEqual(daemon.bootstrap, { type: 'sand-local-exec-file-key', key: null, computerId: machineId });
    assert.deepEqual(daemon.env, {
      SAND_DATA_ROOT: root, SAND_CLIENT_APP_VERSION: '0.30.0', SAND_PACKAGED: '1', ELECTRON_RUN_AS_NODE: '1',
    });
    assert.equal(json(heartbeat).pid, supervisor.child.pid);
    const expiry = json(descriptor).userComputer.expiresAtMs;
    const status = JSON.parse(await run(['status']));
    assert.equal(status.machineId, machineId);
    assert.equal(status.daemonPid, daemon.pid);
    assert.equal(status.daemonAlive, true);
    assert.equal(status.serviceState, 'active');
    assert.equal(status.localToolPermission, 'never');
    assert.equal(status.credentialExpiresAtMs, expiry);
    await run(['run'], { fail: true }); // prevent two supervisors for this host
    await run(['logout'], { fail: true });
    assert.ok(existsSync(join(home, 'service-stop')));
    assert.ok(existsSync(credentials));

    await waitFor(() => json(descriptor).userComputer.expiresAtMs > expiry, 'early credential renewal');
    assert.ok(Date.now() < expiry, 'credential expired before renewal');

    const crash = Date.now();
    process.kill(daemon.pid, 'SIGKILL');
    const restarted = await waitFor(() => {
      const pid = existsSync(discovery) && json(discovery).pid;
      return pid !== daemon.pid && pid;
    }, 'daemon restart');
    assert.ok(Date.now() - crash >= 800, 'missing crash backoff');

    const afterRestart = json(heartbeat).at;
    const renewed = json(descriptor).userComputer.expiresAtMs;
    failNextMint = true;
    await waitFor(() => json(heartbeat).at > afterRestart, 'periodic heartbeat', 25_000);
    await waitFor(() => json(descriptor).userComputer.expiresAtMs > renewed, 'retry after HTTP 503');
    assert.equal(failNextMint, false);
    assert.equal(json(discovery).pid, restarted);

    supervisor.child.kill('SIGTERM');
    const result = await supervisor.exit;
    noSecrets(result.stdout + result.stderr);
    assert.equal(result.code, 0);
    assert.equal(readFileSync(join(root, 'stopped'), 'utf8'), String(restarted));
    assert.ok(!existsSync(heartbeat));
  } finally {
    supervisor.child.kill('SIGTERM');
    await supervisor.exit;
  }

  assert.ok(!existsSync(discovery));
  // A missing backend route must not cause a systemd restart loop.
  unsupportedProtocol = true;
  const rejected = await start(['run']).exit;
  noSecrets(rejected.stdout + rejected.stderr);
  assert.equal(rejected.code, 78);
  assert.match(rejected.stderr, /HTTP 404/);
  unsupportedProtocol = false;

  // Simulate an update that moves the entry point while the service is running.
  const update = start(['run']);
  try {
    const daemon = await waitFor(() => existsSync(discovery) && json(discovery), 'second startup');
    rmSync(script);
    process.kill(daemon.pid, 'SIGKILL');
    const result = await update.exit;
    noSecrets(result.stdout + result.stderr);
    assert.equal(result.code, 78); // RestartPreventExitStatus
    assert.ok(!existsSync(heartbeat));
  } finally {
    update.child.kill('SIGTERM');
    await update.exit;
  }

  await run(['logout']);
  for (const file of [credentials, descriptor, discovery, heartbeat]) assert.ok(!existsSync(file));
  assert.equal(json(machine).machineId, machineId);
  assert.equal(json(settings).localToolPermission, 'never');
  await run(['check', '--local'], { fail: true }); // archive remains, entry no longer resolves
}

const cert = join(home, 'cert.pem');
const key = join(home, 'key.pem');
let server;
try {
  mkdirSync(dirname(script), { recursive: true });
  symlinkSync(process.execPath, app);
  copyFileSync(new URL('./daemon.cjs', import.meta.url), script);
  writeFileSync(join(archive, 'package.json'), '{"version":"0.30.0"}');
  writeFileSync(join(home, 'systemctl'), `#!/bin/sh
[ "$1" = --user ] && [ "$3" = grokbot-headless-rs.service ] || exit 1
case "$2" in
  is-active) echo active ;;
  stop) : > "$HOME/service-stop" ;;
  *) exit 1 ;;
esac
`, { mode: 0o755 });

  execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256',
    '-nodes', '-days', '1', '-subj', '/CN=127.0.0.1', '-addext', 'subjectAltName=IP:127.0.0.1',
    '-keyout', key, '-out', cert], { stdio: 'ignore' });
  server = createServer({ cert: readFileSync(cert), key: readFileSync(key) }, backend);
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  await exercise('https://127.0.0.1:' + server.address().port, cert);
} finally {
  server?.close();
  rmSync(home, { recursive: true, force: true });
}
