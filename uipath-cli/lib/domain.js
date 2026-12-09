import { randomUUID } from 'node:crypto';
import { readFileSync } from 'node:fs';
import sql from 'mssql';
import { integer, outputDir, required, save, secret } from './common.js';
import { backupFile, mapping, plan } from './plan.js';

const migration = readFileSync(new URL('./migration.sql', import.meta.url), 'utf8');
const inventory = `
SELECT 'login' AS kind, Id AS id, ClientId AS client, RedirectUri AS uri
FROM [identity].[ClientRedirectUris]
UNION ALL
SELECT 'logout', Id, ClientId, PostLogoutRedirectUri
FROM [identity].[ClientPostLogoutRedirectUris]
ORDER BY kind, id;`;

function literal(text) {
  return "N'" + text.replaceAll("'", "''") + "'";
}

function rollbackScript(db, changes) {
  const reverse = changes.map(c => ({...c, previous:c.target, target:c.previous}));
  return `-- Run in SSMS on the original instance, in the selected database. SQLCMD mode off.
DECLARE @databaseName sysname = ${literal(db)};
DECLARE @delta nvarchar(max) = ${literal(JSON.stringify(reverse))};
${migration}`;
}

async function backup(pool, database, dir) {
  const path = backupFile(dir, randomUUID());
  const request = () => pool.request().input('file',sql.NVarChar(260),path);
  console.log(`Đang backup trên máy SQL Server: ${path}`);
  await request().input('db',sql.NVarChar(128),database).query(
    'BACKUP DATABASE @db TO DISK = @file WITH COPY_ONLY, CHECKSUM, STOP_ON_ERROR;');
  await request().query('RESTORE VERIFYONLY FROM DISK = @file WITH FILE = 1, CHECKSUM, STOP_ON_ERROR;');
  const {recordset:headers} = await request().query('RESTORE HEADERONLY FROM DISK = @file;');
  const h = headers[0];
  if (headers.length !== 1 || h.DatabaseName !== database || h.BackupType !== 1 ||
      !h.IsCopyOnly || !h.HasBackupChecksums || h.IsDamaged || !h.BackupSetGUID) {
    throw Error('Thông tin bản sao không khớp. Đã dừng trước khi sửa DB.');
  }
  return {path, database, backupSetGUID:h.BackupSetGUID, bytes:h.BackupSize,
    checkedAt:new Date().toISOString(), copyOnly:true, verifyOnlyWithChecksum:true};
}

export async function changeDomain(opts) {
  if (opts.apply && opts['dry-run']) throw Error('Không dùng đồng thời --dry-run và --apply.');
  const rule = mapping(opts.from, opts.to);
  const config = {
    server:required(opts.server ?? process.env.UIPATH_SQL_SERVER, '--server hoặc UIPATH_SQL_SERVER'),
    port:integer(opts.port ?? process.env.UIPATH_SQL_PORT ?? '1433','--port',65535),
    database:required(opts.database ?? process.env.UIPATH_SQL_DATABASE, '--database hoặc UIPATH_SQL_DATABASE'),
    user:required(opts.user ?? process.env.UIPATH_SQL_USER, '--user hoặc UIPATH_SQL_USER'),
    password:secret(opts,'password','UIPATH_SQL_PASSWORD'),
    requestTimeout:integer(opts.timeout ?? '600','--timeout',86400)*1000,
    options:{encrypt:true, trustServerCertificate:Boolean(opts['trust-server-certificate']), appName:'UiPath Host CLI'},
    pool:{max:1,min:0},
  };
  const pool = new sql.ConnectionPool(config);
  try {
    await pool.connect();
    const {recordset:[db]} = await pool.request().query(`
      SELECT DB_NAME() AS dbName, CAST(SERVERPROPERTY('ServerName') AS nvarchar(256)) AS instance,
        CAST(SERVERPROPERTY('InstanceDefaultBackupPath') AS nvarchar(4000)) AS backupDir,
        compatibility_level AS compat FROM sys.databases WHERE database_id=DB_ID() AND database_id>4;`);
    if (!db || db.dbName !== config.database || db.compat < 130) {
      throw Error('Kiểm tra đúng tên database (kể cả hoa/thường) và compatibility level từ 130.');
    }
    const readRows = async () => (await pool.request().query(inventory)).recordset;
    const before = await readRows();
    const changes = plan(before,rule);
    const login = changes.filter(c => c.kind === 'login').length;
    console.log(`${config.server}:${config.port} / ${db.dbName} — ${login} login, ${changes.length-login} logout.`);
    // Query strings and fragments may contain sensitive information.
    const publicUrl = uri => uri.split(/[?#]/,1)[0].replace(/[\x00-\x1f\x7f]/g,'');
    for (const row of changes) console.log(`${row.kind} #${row.id} client ${row.client}: ${publicUrl(row.previous)} -> ${publicUrl(row.target)}`);
    if (!changes.length) { console.log('Không có URL khớp. Không ghi DB.'); return; }
    if (!opts.apply) { console.log('DRY RUN — chỉ đọc. Dùng --apply để backup, xác minh rồi cập nhật.'); return; }

    const output = outputDir(opts.out,'migration');
    const target = {server:config.server,port:config.port,database:db.dbName,instance:db.instance};
    console.log(`Hồ sơ trên máy chạy CLI: ${output}`);
    save(output,'plan.json',{...target,changes});
    save(output,'rollback.sql',rollbackScript(db.dbName,changes));
    const receipt = await backup(pool,db.dbName,opts['backup-dir'] ?? db.backupDir);
    save(output,'backup.json',receipt);
    console.log(`Backup đã xác minh: ${receipt.backupSetGUID}`);
    if (JSON.stringify(await readRows()) !== JSON.stringify(before)) {
      throw Error('Danh sách callback đã đổi trong lúc backup. Không ghi DB. Hãy xem trước lại.');
    }
    await pool.request().input('databaseName',sql.NVarChar(128),db.dbName)
      .input('delta',sql.NVarChar(sql.MAX),JSON.stringify(changes)).query(migration);
    const updated = new Map(changes.map(c => [c.kind + ':' + c.id,c.target]));
    const expected = before.map(r => ({...r,uri:updated.get(r.kind + ':' + r.id) ?? r.uri}));
    const after = await readRows();
    if (JSON.stringify(after) !== JSON.stringify(expected)) {
      throw Error(`Giao dịch đã commit nhưng dữ liệu đọc lại có khác biệt. Kiểm tra ${output} trước khi tiếp tục.`);
    }
    save(output,'result.json',{...target,login,logout:changes.length-login,unchanged:before.length-changes.length,
      committedAndVerifiedAt:new Date().toISOString(),backup:receipt});
    console.log(`Đã commit và kiểm tra ${changes.length} URL. Hoàn tác có kiểm tra bằng ${output}/rollback.sql`);
  } finally {
    await pool.close();
  }
}
