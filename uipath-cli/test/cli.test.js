import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { X509Certificate, createPrivateKey, randomBytes } from 'node:crypto';
import { createSecureContext } from 'node:tls';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { mapping, plan, backupFile } from '../lib/plan.js';

const cli = fileURLToPath(new URL('../cli.js',import.meta.url));
const pass = randomBytes(18).toString('hex');
function run(...args) {
  const res = spawnSync(process.execPath,[cli,...args],{encoding:'utf8',windowsHide:true,timeout:30000,
    env:{...process.env,UIPATH_PFX_PASSWORD:'',UIPATH_CA_PASSWORD:pass,TEST_PFX_PASSWORD:pass}});
  assert.ok(!res.error,res.error?.message);
  assert.ok(!(res.stdout + res.stderr).includes(pass));
  return res;
}

test('help và lỗi tham số không cần kết nối DB', () => {
  for (const cmd of [[],['--help'],['help','cert'],['domain','--help']]) {
    const r = run(...cmd);
    assert.equal(r.status,0);
    assert.match(r.stdout,/Ví dụ/);
  }
  for (const args of [['oops'],['cert','--domain','x','--format','pfx'],['cert','--domain','host:443'],
      ['cert','--domain','test.org','--san','bad\n[req]'],['cert','--domain','x','--format','zip'],
      ['domain','--from','x','--to','y','--apply','--dry-run'],['domain','--from','x','--from','z','--to','y']]) {
    assert.notEqual(run(...args).status,0,args.join(' '));
  }
});

test('CA mới, SAN, PEM, CER và PFX. Dùng lại khóa CA mã hóa', t => {
  const dir = mkdtempSync(join(tmpdir(),'uipath-cli-cert-'));
  t.after(() => rmSync(dir,{recursive:true,force:true}));
  const first = join(dir,'first issue');
  const create = run('cert','--domain','uipath-alb.localhost','--san','localhost,127.0.0.1','--san','::1',
    '--format','pem,cer,pfx','--out',first,'--days','90','--save-ca-key','--pfx-password-env','TEST_PFX_PASSWORD');
  assert.equal(create.status,0,create.stderr);
  const read = file => readFileSync(join(first,file));
  const root = new X509Certificate(read('ca.cer'));
  const leaf = new X509Certificate(read('server.pem'));
  assert.ok(root.ca && !leaf.ca && leaf.verify(root.publicKey));
  assert.deepEqual(leaf.raw,read('server.cer'));
  assert.ok(leaf.checkHost('localhost') && leaf.checkHost('uipath-alb.localhost') && leaf.checkIP('127.0.0.1') && leaf.checkIP('::1'));
  assert.ok(leaf.checkPrivateKey(createPrivateKey(read('server.key.pem'))));
  assert.ok(root.checkPrivateKey(createPrivateKey({key:read('ca.key.pem'),passphrase:pass})));
  assert.match(read('ca.key.pem').toString(),/ENCRYPTED PRIVATE KEY/);
  assert.ok(!read('ca.pem').toString().includes('PRIVATE KEY'));
  assert.ok(!readdirSync(first).includes('.working'));
  createSecureContext({pfx:read('server.pfx'),passphrase:pass});
  assert.throws(() => createSecureContext({pfx:read('server.pfx'),passphrase:'incorrect'}));
  createSecureContext({key:read('haproxy.pem'),cert:read('haproxy.pem')});
  assert.notEqual(run('cert','--domain','test.org','--out',first).status,0);
  const second = join(dir,'second');
  const sign = run('cert','--domain','second.test','--ca-key',join(first,'ca.key.pem'),
    '--ca-cert',join(first,'ca.cer'),'--format','cer','--out',second);
  assert.equal(sign.status,0,sign.stderr);
  assert.ok(new X509Certificate(readFileSync(join(second,'server.cer'))).verify(root.publicKey));
  assert.deepEqual(readdirSync(second).sort(),['ca.cer','certificate.json','server.cer','server.key.pem']);
  const third = join(dir,'third');
  const passwordFile = join(dir,'password.txt');
  writeFileSync(passwordFile,pass+'\r\n');
  const pfx = run('cert','--domain','127.0.0.1','--format','pfx','--pfx-password-file',passwordFile,'--out',third);
  assert.equal(pfx.status,0,pfx.stderr);
  assert.deepEqual(readdirSync(third).sort(),['ca.cer','certificate.json','server.pfx']);
  createSecureContext({pfx:readFileSync(join(third,'server.pfx')),passphrase:pass});
});

const row = (uri,id=1,client=7) => ({kind:'login',id,client,uri});
test('khớp đúng host và port, giữ path, query, dấu / và fragment', () => {
  const input = [
    'https://old.example','HTTP://OLD.example/','https://old.example/a%2fb?next=old.example#ok',
    'https://old.example:443/','https://old.example.net/','https://other.example/?x=old.example',
    'https://sub.old.example/','https://user@old.example','app://old.example'
  ].map((s,i)=>row(s,i));
  const changes = plan(input,mapping('old.example','new.example:19444'));
  assert.deepEqual(changes.map(c=>c.target),['https://new.example:19444','HTTP://new.example:19444/',
    'https://new.example:19444/a%2fb?next=old.example#ok']);
  assert.equal(plan(input,mapping('https://old.example/','https://new.example')).length,2);
  assert.equal(plan(input,mapping('old.example:443','new.example')).length,1);
});
test('chặn tham số mơ hồ, trùng callback và backup path không hợp lệ', () => {
  for (const bad of ['a/b','https://a','http://x:test','bad:0','bad:65536','a@b','*.test','a//','x?y','']) {
    assert.throws(()=>mapping(bad,'other.test'));
  }
  assert.throws(()=>mapping('test','test'));
  assert.throws(()=>plan([row('https://a/x'),row('https://b/x',2)],mapping('a','b')),/Trùng/);
  assert.equal(plan([row('https://a/x'),row('https://b/x',2,8)],mapping('a','b')).length,1);
  assert.equal(backupFile('/var/opt/mssql/data/','id'),'/var/opt/mssql/data/UiPath-callbacks-id.bak');
  assert.equal(backupFile('D:\\backup','id'),'D:\\backup\\UiPath-callbacks-id.bak');
  assert.throws(()=>backupFile('../tmp','id'));
});
