#!/usr/bin/env node
import { parseArgs } from 'node:util';
import { issueCertificate } from './lib/cert.js';

const help = {
  main: `UiPath Host CLI — Orchestrator Standalone 23.4

  node cli.js cert   --domain <host> [--format pem|cer|pfx] [tùy chọn]
  node cli.js domain --from <cũ> --to <mới> [kết nối SQL] [--apply]

  cert      Tạo root CA tự ký và cấp cert TLS cho máy chủ, hoặc dùng CA sẵn có.
  domain    Xem trước hoặc thay domain callback login/logout trong SQL Server.

Ví dụ
  node cli.js cert --domain uipath-alb.localhost --format pem,cer --out ./out/lab
  node cli.js domain --from desktop-e3pmat2 --to uipath-alb.localhost:19444 --server localhost --database UiPath --user dboperator

Dùng "node cli.js cert --help" hoặc "node cli.js domain --help" để xem đầy đủ.
Dùng "node cli.js --version" để xem phiên bản.`,
  cert: `node cli.js cert --domain <DNS hoặc IP> [tùy chọn]

  --domain HOST           Tên chính, không kèm giao thức hay port.
  --san HOST[,HOST]       DNS/IP bổ sung, có thể lặp lại.
  --format pem|cer|pfx    Mặc định pem. Có thể chọn nhiều, ví dụ pem,cer,pfx.
  --out DIR               Thư mục mới, mặc định out/tls-<mã>.
  --days N                Số ngày hiệu lực, mặc định 180, tối đa 3650.
  --bits 2048|3072|4096   Độ dài khóa RSA máy chủ, mặc định 2048.
  --ca-name NAME          Tên CA mới (tối đa 64 ký tự ASCII).
  --save-ca-key           Lưu khóa CA mã hóa để cấp thêm cert (mặc định hủy).
  --ca-cert FILE          Root CA PEM hoặc CER có sẵn, dùng cùng --ca-key.
  --ca-key FILE           Khóa riêng PEM của CA có sẵn.
  --ca-password-env VAR   Tên biến chứa mật khẩu CA, mặc định UIPATH_CA_PASSWORD.
  --ca-password-file FILE Đọc mật khẩu CA từ file một dòng.
  --pfx-password-env VAR  Tên biến chứa mật khẩu PFX, mặc định UIPATH_PFX_PASSWORD.
  --pfx-password-file FILE  Đọc mật khẩu PFX từ file một dòng.
  --openssl FILE          OpenSSL 3+, mặc định tìm trong PATH hoặc Git for Windows.
  -h, --help              Hiển thị hướng dẫn.

Ví dụ
  node cli.js cert --domain uipath-alb.localhost --san localhost,127.0.0.1 --format pem --out ./out/edge
  node cli.js cert --domain orch.example.org --format cer --days 90 --out ./out/cer
  node cli.js cert --domain orch.example.org --format pfx --pfx-password-env UIPATH_PFX_PASSWORD
  node cli.js cert --domain a.example.org --save-ca-key --out ./out/first
  node cli.js cert --domain b.example.org --ca-cert ./out/first/ca.cer --ca-key ./out/first/ca.key.pem

PFX cần mật khẩu. Dùng --save-ca-key cần mật khẩu CA.
CER không chứa khóa riêng. CLI xuất server.key.pem riêng cho PEM/CER.
Chỉ import ca.cer sau khi đối chiếu fingerprint. Không tự sửa Trusted Root hoặc IIS.`,
  domain: `node cli.js domain --from OLD --to NEW [kết nối SQL] [--dry-run | --apply]

  --from OLD, --to NEW    Cả hai là host[:port] hoặc cả hai là URL gốc.
                          Host trần khớp cả HTTP/HTTPS, giữ nguyên giao thức.
                          Port khớp chính xác. Không đổi path, query hoặc fragment.
  --server HOST           SQL Server (UIPATH_SQL_SERVER).
  --port N                TCP port (UIPATH_SQL_PORT, mặc định 1433).
  --database NAME         DB chứa schema identity (UIPATH_SQL_DATABASE).
  --user USER             Tài khoản SQL (UIPATH_SQL_USER).
  --password-env VAR      Biến chứa mật khẩu SQL, mặc định UIPATH_SQL_PASSWORD.
  --password-file FILE    File mật khẩu SQL một dòng, thay cho biến môi trường.
  --trust-server-certificate  Tin cert SQL tự ký, chỉ dùng trong lab đã xác minh.
  --timeout N             Giới hạn mỗi lệnh SQL, mặc định 600 giây.
  --dry-run               Chỉ xem trước, mặc định.
  --apply                 Backup FULL COPY_ONLY CHECKSUM, VERIFYONLY rồi cập nhật.
  --backup-dir DIR        Thư mục có sẵn TRÊN SQL SERVER. Mặc định backup dir của SQL.
  --out DIR               Thư mục mới trên máy chạy CLI để lưu plan và rollback.sql.
  -h, --help              Hiển thị hướng dẫn.

Ví dụ sau khi đặt UIPATH_SQL_PASSWORD
  node cli.js domain --server localhost --database UiPath --user dboperator --from desktop-e3pmat2 --to uipath-alb.localhost:19444 --trust-server-certificate --dry-run
  node cli.js domain --server localhost --database UiPath --user dboperator --from desktop-e3pmat2 --to uipath-alb.localhost:19444 --trust-server-certificate --apply --backup-dir /var/opt/mssql/data --out ./out/change-01

Ví dụ chỉ đổi HTTPS khi đã đặt các biến UIPATH_SQL_*
  node cli.js domain --from https://old.example.org --to https://new.example.org

Thay thế cho tất cả client khớp trong identity.ClientRedirectUris và
identity.ClientPostLogoutRedirectUris. Domain cũ có thể mất quyền đăng nhập.
Không sửa license, cert, file config hay DNS. Xem README.md để hoàn tác.`,
};

const shared = {help:{type:'boolean',short:'h'},out:{type:'string'}};
const strings = names => Object.fromEntries(names.split(' ').map(n => [n,{type:'string'}]));
const options = {
  cert:{...shared,...strings('domain format days bits ca-name ca-cert ca-key ca-password-env ca-password-file pfx-password-env pfx-password-file openssl'),
    san:{type:'string',multiple:true},'save-ca-key':{type:'boolean'}},
  domain:{...shared,...strings('from to server port database user password-env password-file timeout backup-dir'),
    'dry-run':{type:'boolean'},apply:{type:'boolean'},'trust-server-certificate':{type:'boolean'}},
};

async function main([command, ...args]) {
  if (command === 'help') { command = args.shift(); args = ['--help']; }
  if (!command || command === '--help' || command === '-h') return console.log(help.main);
  if (command === '--version' || command === '-v') return console.log('1.0.0');
  if (!Object.hasOwn(options,command)) throw Error('Lệnh không hợp lệ. Dùng node cli.js --help.');
  const {values,tokens} = parseArgs({args,options:options[command],tokens:true,strict:true});
  if (values.help) return console.log(help[command]);
  const seen = new Set();
  for (const {name,value} of tokens) {
    if (seen.has(name) && name !== 'san') throw Error(`Tham số --${name} bị lặp.`);
    if (typeof value === 'string' && !value.trim()) throw Error(`Giá trị --${name} trống.`);
    seen.add(name);
  }
  if (command === 'cert') return issueCertificate(values);
  const {changeDomain} = await import('./lib/domain.js');
  await changeDomain(values);
}

main(process.argv.slice(2)).catch(error => {
  console.error('Lỗi:',error.message);
  if (error.code === 'ERR_MODULE_NOT_FOUND') console.error('Chạy npm ci trong thư mục uipath-cli.');
  process.exitCode = 1;
});
