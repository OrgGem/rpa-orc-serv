// Explicit integration test only. No credentials or database from the host are used.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync, existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import sql from 'mssql';

const cli = fileURLToPath(new URL('../cli.js',import.meta.url));
const password = 'Lab1!' + randomBytes(20).toString('hex');
const docker = (...args) => execFileSync('docker',args,{encoding:'utf8',windowsHide:true,
  env:{...process.env,MSSQL_SA_PASSWORD:password}}).trim();

test('SQL Server 2022 — preview, backup failures, apply, idempotence and guarded rollback', {timeout:200000}, async t => {
  const dir = mkdtempSync(join(tmpdir(),'uipath-cli-db-'));
  t.after(() => rmSync(dir,{recursive:true,force:true}));
  const container = docker('run','--rm','--pull=never','-d','--memory=3g','--cpus=2',
    '-e','ACCEPT_EULA=Y','-e','MSSQL_PID=Developer','-e','MSSQL_SA_PASSWORD',
    '-p','127.0.0.1::1433','mcr.microsoft.com/mssql/server:2022-latest');
  assert.match(container,/^[0-9a-f]{64}$/);
  let pool;
  try {
    const port = Number(docker('port',container,'1433/tcp').split(':').at(-1));
    assert.ok(port > 0 && port !== 1433);
    const config = {server:'localhost',port,user:'sa',password,database:'master',
      options:{encrypt:true,trustServerCertificate:true},connectionTimeout:3000};
    for (let i=0;i<55;i++) {
      try {
        pool = await new sql.ConnectionPool(config).connect();
        break;
      } catch { await delay(1200); }
    }
    assert.ok(pool, 'The disposable SQL Server did not start');
    await pool.request().query('CREATE DATABASE [UiPath_CLI_Test]');
    await pool.close();
    pool = await new sql.ConnectionPool({...config,database:'UiPath_CLI_Test'}).connect();
    const query = async text => (await pool.request().query(text)).recordset;
    await query('CREATE SCHEMA [identity]');
    await query(`CREATE TABLE [identity].[ClientRedirectUris](Id int PRIMARY KEY, ClientId int, RedirectUri nvarchar(2048));
      CREATE TABLE [identity].[ClientPostLogoutRedirectUris](Id int PRIMARY KEY, ClientId int, PostLogoutRedirectUri nvarchar(2048));
      INSERT [identity].[ClientRedirectUris] VALUES
        (7,7,N'https://old.test/oidc/login'), (8,7,N'http://old.test/oidc/login'),
        (9,8,N'https://old.test.evil.example/path'),(10,9,N'https://old.test:443/other'),
        (11,10,N'https://OLD.test/v1/A%2Fb?q=O''Neil#abc');
      INSERT [identity].[ClientPostLogoutRedirectUris] VALUES
        (3,7,N'https://old.test'),(4,7,N'https://old.test/'),(7,7,N'http://old.test/'),
        (10,8,N'https://other.test/?next=old.test');`);
    const snapshot = () => query(`SELECT 'a' AS kind, Id, ClientId, RedirectUri AS uri FROM [identity].[ClientRedirectUris]
      UNION ALL SELECT 'b', Id, ClientId, PostLogoutRedirectUri FROM [identity].[ClientPostLogoutRedirectUris] ORDER BY kind,Id`);
    const before = await snapshot();
    const run = (out, ...extra) => {
      const result = spawnSync(process.execPath,[cli,'domain','--from','old.test','--to','uipath-alb.localhost:19444',
        '--server','localhost','--port',String(port),'--database','UiPath_CLI_Test','--user','sa',
        '--trust-server-certificate','--out',join(dir,out),...extra],{encoding:'utf8',windowsHide:true,
        env:{...process.env,UIPATH_SQL_PASSWORD:password},timeout:45000});
      assert.ok(!result.error,result.error?.message);
      assert.ok(!(result.stdout+result.stderr).includes(password));
      return result;
    };
    const preview = run('preview');
    assert.equal(preview.status,0,preview.stderr);
    assert.match(preview.stdout,/3 login, 3 logout/);
    assert.ok(!preview.stdout.includes("O'Neil"));
    assert.ok(!existsSync(join(dir,'preview')));
    assert.deepEqual(await snapshot(),before);
    const bad = run('bad','--apply','--backup-dir','/missing/path/for-test');
    assert.notEqual(bad.status,0);
    assert.ok(!existsSync(join(dir,'bad','backup.json')));
    assert.deepEqual(await snapshot(),before);
    const ok = run('change','--apply','--backup-dir','/var/opt/mssql/data');
    assert.equal(ok.status,0,ok.stdout + ok.stderr);
    const read = file => readFileSync(join(dir,'change',file),'utf8');
    const receipt = JSON.parse(read('result.json'));
    assert.ok(receipt.backup.verifyOnlyWithChecksum && receipt.backup.copyOnly);
    assert.equal(receipt.unchanged,3);
    assert.ok(Number(receipt.backup.bytes)>0);
    const after = await snapshot();
    assert.equal(after[0].uri,'https://uipath-alb.localhost:19444/oidc/login');
    assert.equal(after[1].uri,'http://uipath-alb.localhost:19444/oidc/login');
    assert.equal(after[4].uri,"https://uipath-alb.localhost:19444/v1/A%2Fb?q=O'Neil#abc");
    assert.equal(after[5].uri,'https://uipath-alb.localhost:19444');
    for (const i of [2,3,8]) assert.deepEqual(after[i],before[i]);
    const again = run('repeat','--apply');
    assert.equal(again.status,0,again.stderr);
    assert.ok(!existsSync(join(dir,'repeat')));
    // Conflict in the second table must roll back the updates to the first.
    await query("UPDATE [identity].[ClientPostLogoutRedirectUris] SET PostLogoutRedirectUri='https://other.test/' WHERE Id=3");
    const conflicted = await snapshot();
    await assert.rejects(query(read('rollback.sql')), /Logout registrations changed/);
    assert.deepEqual(await snapshot(),conflicted);
    await query("UPDATE [identity].[ClientPostLogoutRedirectUris] SET PostLogoutRedirectUri='https://uipath-alb.localhost:19444' WHERE Id=3");
    await query(read('rollback.sql'));
    assert.deepEqual(await snapshot(),before);
    const repeat = run('default-backup-dir','--apply');
    assert.equal(repeat.status,0,repeat.stdout+repeat.stderr);
    assert.deepEqual(await snapshot(),after);
  } finally {
    try { await pool?.close(); } finally { docker('rm','-f',container); }
  }
});
