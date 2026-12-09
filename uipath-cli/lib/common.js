import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { isIP } from 'node:net';
import { join, resolve } from 'node:path';
import { domainToASCII } from 'node:url';

export function required(value, label) {
  if (typeof value !== 'string' || !value.trim()) throw Error(`Thiếu ${label}.`);
  return value;
}

export function integer(value, label, max) {
  if (!/^[1-9]\d*$/.test(value) || Number(value) > max) {
    throw Error(`${label} phải là số nguyên trong khoảng 1–${max}.`);
  }
  return Number(value);
}

export function hostname(input, { ip = false } = {}) {
  if (ip && isIP(input)) return input;
  if (!input || /[\s/\\?#@:%[\]\x00-\x1f]/u.test(input)) throw Error('Tên host không hợp lệ.');
  const host = domainToASCII(input).toLowerCase();
  const validLabel = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;
  if (!host || host.length > 253 || host.split('.').some(x => !validLabel.test(x)) ||
      (/^[\d.]+$/.test(host) && (!isIP(input) || host !== input))) {
    throw Error('Cần hostname DNS hoặc IP hợp lệ. Không dùng wildcard.');
  }
  return host;
}

export function secret(opts, prefix, defaultEnv, optional = false) {
  const file = opts[prefix + '-file'];
  const env = opts[prefix + '-env'];
  if (file && env) throw Error(`Chỉ chọn một nguồn cho ${prefix}.`);
  const value = file ? readFileSync(file, 'utf8').replace(/\r?\n$/, '') : process.env[env ?? defaultEnv];
  if (optional && !env && !file && value === undefined) return '';
  if (!value || /[\x00\r\n]/.test(value)) {
    throw Error(`Cần mật khẩu một dòng qua ${env ?? defaultEnv} hoặc --${prefix}-file.`);
  }
  return value;
}

export function outputDir(out, prefix) {
  const dir = resolve(out ?? join('out', prefix + '-' + randomUUID().slice(0, 12)));
  mkdirSync(resolve(dir, '..'), { recursive: true, mode: 0o700 });
  try { mkdirSync(dir, { mode: 0o700 }); }
  catch (e) {
    if (e.code === 'EEXIST') throw Error(`Thư mục đã tồn tại, hãy chọn --out mới: ${dir}`);
    throw e;
  }
  if (process.platform === 'win32') {
    const system32 = join(process.env.SystemRoot, 'System32');
    const user = execFileSync(join(system32, 'whoami.exe'), ['/user', '/fo', 'csv', '/nh'], {encoding:'utf8'});
    const sid = user.match(/S-1-[0-9-]+/)?.[0];
    if (!sid) throw Error('Không xác định được SID cho thư mục đầu ra.');
    execFileSync(join(system32, 'icacls.exe'), [dir, '/inheritance:r', '/grant:r',
      `*${sid}:(OI)(CI)F`, '*S-1-5-18:(OI)(CI)F', '*S-1-5-32-544:(OI)(CI)F'], {windowsHide:true});
  }
  return dir;
}

export function save(dir, name, data) {
  const content = Buffer.isBuffer(data) || typeof data === 'string' ? data : JSON.stringify(data, null, 2) + '\n';
  writeFileSync(join(dir, name), content, { flag:'wx', mode:0o600 });
}
