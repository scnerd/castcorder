import { spawn } from 'node:child_process';
import { rmSync } from 'node:fs';
import { join } from 'node:path';
import { ctx } from './ctx.mjs';
import { VERSION } from './version.mjs';
import { waitFor } from './helpers.mjs';

// A host for one section, with a rendezvous of its own if `rendezvous`:
// { HTTP, LIB, link, log(), host, rendezvous } (the last two its processes). e2e.mjs kills every process listed in
// ctx.procs and writes its log to test-results/host-<name>-<mode>.log.
export async function ownHost(name, { room = name, rendezvous = false, args = [] } = {}) {
  const { exe, dist, RESULTS, MODE } = ctx;
  const start = (what, file, argv) => {
    const p = spawn(file, argv, { stdio: ['ignore', 'pipe', 'pipe'] });
    const st = { name: what, p, out: '', err: '' };
    p.stdout.on('data', (d) => { st.out += d.toString(); });
    p.stderr.on('data', (d) => { st.err += d.toString(); });
    (ctx.procs = ctx.procs || []).push(st);
    return st;
  };
  const said = (st, re) => waitFor(() => st.out.match(re), st.name + ' says ' + re, 20000);
  const LIB = join(RESULTS, 'library-' + name + '-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  const argv = ['--dist', dist, '--library', LIB, '--room', room,
    // Firefox offers no loopback candidate.
    '--bind', MODE === 'firefox' ? '0.0.0.0' : '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', ...args];
  let rv = null;
  if (rendezvous) {
    const rvExe = join(exe, '..', process.platform === 'win32' ? 'castcorder-rendezvous.exe' : 'castcorder-rendezvous');
    rv = start('rv-' + name, rvExe, ['--listen', '127.0.0.1:0', '--stun', '127.0.0.1:0', '--client', VERSION + '=' + dist]);
    argv.push('--rendezvous', 'http://' + (await said(rv, /RENDEZVOUS_READY http=(\S+)/))[1]);
  }
  const host = start('host-' + name, exe, argv);
  const HTTP = (await said(host, /HOST_READY http=(\S+)/))[1];
  const link = rendezvous ? (await said(host, /CALL_LINK (\S+)/))[1] : null;
  return { HTTP, LIB, link, log: () => host.err, host: host.p, rendezvous: rv?.p };
}
