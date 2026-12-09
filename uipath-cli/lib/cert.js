import { spawnSync } from 'node:child_process';
import { X509Certificate, randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { isIP } from 'node:net';
import { join, resolve } from 'node:path';
import { hostname, integer, outputDir, required, save, secret } from './common.js';

function findOpenSSL(explicit) {
  const candidates = explicit ? [explicit] : ['openssl'];
  if (!explicit && process.platform === 'win32') {
    for (const base of [process.env.ProgramFiles, process.env['ProgramFiles(x86)']].filter(Boolean)) {
      candidates.push(join(base, 'Git', 'usr', 'bin', 'openssl.exe'), join(base, 'OpenSSL-Win64', 'bin', 'openssl.exe'));
    }
  }
  for (const file of candidates) {
    const probe = spawnSync(file, ['version'], { encoding:'utf8', windowsHide:true });
    if (probe.status === 0 && /^OpenSSL (?:3|[4-9])\./.test(probe.stdout)) return file;
  }
  throw Error('Cần OpenSSL 3+. Dùng --openssl để chỉ đường dẫn đến openssl.exe.');
}

export function issueCertificate(opts) {
  const domain = hostname(required(opts.domain, '--domain'), { ip:true });
  const names = [...new Set([domain, ...(opts.san ?? []).flatMap(x => x.split(',')).map(x => hostname(x.trim(), {ip:true}))])];
  const formats = new Set((opts.format ?? 'pem').toLowerCase().split(',').map(x => x.trim()));
  if ([...formats].some(x => !['pem','cer','pfx'].includes(x))) throw Error('--format nhận pem, cer, pfx hoặc danh sách cách nhau bằng dấu phẩy.');
  const days = integer(opts.days ?? '180', '--days', 3650);
  const bits = opts.bits ?? '2048';
  if (!['2048','3072','4096'].includes(bits)) throw Error('--bits nhận 2048, 3072 hoặc 4096.');
  const reuse = Boolean(opts['ca-cert'] || opts['ca-key']);
  if (reuse && (!opts['ca-cert'] || !opts['ca-key'] || opts['save-ca-key'] || opts['ca-name'])) {
    throw Error('Dùng cả --ca-cert và --ca-key khi ký bằng CA có sẵn. Không kèm --save-ca-key hoặc --ca-name.');
  }
  const caName = opts['ca-name'] ?? 'UiPath Lab CA ' + randomBytes(4).toString('hex');
  if (!/^[a-zA-Z0-9][a-zA-Z0-9 ._-]{0,63}$/.test(caName)) throw Error('--ca-name cần 1–64 ký tự chữ Latin, số, khoảng trắng hoặc ._-');
  if (!formats.has('pfx') && (opts['pfx-password-env'] || opts['pfx-password-file'])) throw Error('Chọn --format pfx để dùng mật khẩu PFX.');
  if (!reuse && !opts['save-ca-key'] && (opts['ca-password-env'] || opts['ca-password-file'])) throw Error('Thêm --save-ca-key để lưu khóa CA mã hóa.');
  const pfxPassword = formats.has('pfx') ? secret(opts, 'pfx-password', 'UIPATH_PFX_PASSWORD') : '';
  const caPassword = (reuse || opts['save-ca-key']) ? secret(opts, 'ca-password', 'UIPATH_CA_PASSWORD', reuse) : '';
  const openssl = findOpenSSL(opts.openssl);
  const existing = reuse ? new X509Certificate(readFileSync(opts['ca-cert'])) : null;
  if (existing && (!existing.ca || !existing.verify(existing.publicKey) || !existing.checkIssued(existing) ||
      Date.parse(existing.validFrom) > Date.now() || Date.parse(existing.validTo) < Date.now() + days * 86400000)) {
    throw Error('Cần root CA tự ký, còn hiệu lực đến sau ngày hết hạn cert máy chủ.');
  }
  if (reuse && !existsSync(opts['ca-key'])) throw Error('Không thấy file khóa CA.');
  const dir = outputDir(opts.out, 'tls');
  const work = join(dir, '.working');
  mkdirSync(work, {mode:0o700});
  const read = name => readFileSync(join(work, name));
  function run(args, pass = '') {
    const result = spawnSync(openssl, args, {
      cwd:work, input:pass + '\n', windowsHide:true, encoding:'utf8',
      env:{...process.env, OPENSSL_CONF:join(work, 'openssl.cnf')},
    });
    if (result.status !== 0) {
      const reason = result.stderr?.split(/\r?\n/).find(s => s && !/^[+.*-]+$/.test(s));
      throw Error(`OpenSSL ${args[0]} thất bại. ${reason ?? result.error?.message ?? ''}`);
    }
  }
  try {
    const sans = names.map(x => (isIP(x) ? 'IP:' : 'DNS:') + x).join(',');
    save(work, 'openssl.cnf', `[req]
distinguished_name = dn
prompt = no
[dn]
CN = UiPath Lab
[root]
basicConstraints = critical,CA:true,pathlen:0
keyUsage = critical,keyCertSign,cRLSign
extendedKeyUsage = serverAuth
subjectKeyIdentifier = hash
[server]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature,keyEncipherment
extendedKeyUsage = serverAuth
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid,issuer
subjectAltName = ${sans}
`);
    const caKey = reuse ? resolve(opts['ca-key']) : 'ca.key.pem';
    if (reuse) {
      save(work, 'ca.pem', existing.toString());
    } else {
      run(['genpkey','-algorithm','RSA','-pkeyopt','rsa_keygen_bits:3072','-out',caKey,
        ...(caPassword ? ['-aes-256-cbc','-pass','stdin'] : [])], caPassword);
      run(['req','-new','-x509','-sha256','-key',caKey,'-passin','stdin','-subj','/CN=' + caName,
        '-extensions','root','-days',String(days + 365),'-out','ca.pem'], caPassword);
    }
    run(['req','-new','-newkey','rsa:' + bits,'-noenc','-sha256','-keyout','server.key.pem',
      '-subj','/CN=' + (domain.length > 64 ? 'UiPath TLS' : domain),'-out','server.csr']);
    run(['x509','-req','-in','server.csr','-CA','ca.pem','-CAkey',caKey,'-passin','stdin',
      '-set_serial','0x01' + randomBytes(18).toString('hex'),'-days',String(days),'-sha256',
      '-extfile','openssl.cnf','-extensions','server','-out','server.pem'], caPassword);
    run(['verify','-CAfile','ca.pem','-purpose','sslserver',isIP(domain) ? '-verify_ip' : '-verify_hostname',domain,'server.pem']);
    const root = new X509Certificate(read('ca.pem'));
    const leaf = new X509Certificate(read('server.pem'));
    if (!leaf.verify(root.publicKey) || !names.every(x => isIP(x) ? leaf.checkIP(x) : leaf.checkHost(x))) {
      throw Error('Chuỗi ký hoặc SAN không khớp.');
    }
    if (formats.has('pfx')) {
      run(['pkcs12','-export','-in','server.pem','-inkey','server.key.pem','-certfile','ca.pem',
        '-name',domain,'-passout','stdin','-out','server.pfx'], pfxPassword);
      run(['pkcs12','-in','server.pfx','-passin','stdin','-noout'], pfxPassword);
      save(dir,'server.pfx',read('server.pfx'));
    }
    save(dir,'ca.cer',root.raw);
    if (formats.has('pem')) {
      save(dir,'ca.pem',read('ca.pem'));
      save(dir,'server.pem',read('server.pem'));
      save(dir,'haproxy.pem',Buffer.concat([read('server.pem'),read('server.key.pem')]));
    }
    if (formats.has('cer')) save(dir,'server.cer',leaf.raw);
    if (formats.has('pem') || formats.has('cer')) save(dir,'server.key.pem',read('server.key.pem'));
    if (opts['save-ca-key']) save(dir,'ca.key.pem',read('ca.key.pem'));
    const info = {domain, names, formats:[...formats], expires:new Date(leaf.validTo).toISOString(),
      issuer:root.subject, caSHA256:root.fingerprint256, caThumbprint:root.fingerprint.replaceAll(':',''),
      serverSHA256:leaf.fingerprint256, caKey:reuse ? 'external' : opts['save-ca-key'] ? 'encrypted' : 'discarded'};
    save(dir,'certificate.json',info);
    console.log(`Đã cấp cert cho ${names.join(', ')} đến ${info.expires}.\nThư mục: ${dir}\nCA SHA-256: ${root.fingerprint256}`);
    console.log('Chỉ chia sẻ ca.cer để thiết lập tin cậy. CLI không tự cài CA vào Windows.');
    if (info.caKey === 'discarded') console.log('Khóa CA tạm đã được dùng cho lần cấp này và không được lưu lại.');
  } finally {
    rmSync(work, { recursive:true, force:true });
  }
}
