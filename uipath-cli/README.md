# UiPath Host CLI

Hai lệnh phục vụ UiPath Orchestrator Standalone 23.4 trên SQL Server.

| Lệnh | Công dụng |
| --- | --- |
| `cert` | Tạo root CA tự ký và cấp chứng thư TLS cho một máy chủ, hoặc dùng lại root CA có sẵn. |
| `domain` | Xem trước và thay domain của callback đăng nhập, đăng xuất trong schema `identity`. |

## Bắt đầu

Cần Node.js 22+ và npm. Lệnh `cert` cần OpenSSL 3+. Trên Windows, CLI tự tìm OpenSSL trong PATH và Git for Windows. Có thể chỉ định `--openssl "C:\Program Files\Git\usr\bin\openssl.exe"`. Lệnh `domain` dùng SQL Authentication qua TCP.

Chạy trong thư mục `uipath-cli`. Trên Windows PowerShell có thể thay `npm` bằng `npm.cmd`.

```powershell
npm ci
node cli.js --help
node cli.js cert --help
node cli.js domain --help
```

Nếu đã có gói npm, cài bằng `npm install -g ./uipath-host-cli-1.0.0.tgz`. Sau đó thay `node cli.js` bằng `uipath-host` trong các ví dụ. CLI không tự cài dịch vụ, không đổi DNS, IIS, Windows Trusted Root, license hay khóa ký token Identity.

## 1. Cấp chứng thư TLS

### PEM cho HAProxy hoặc Nginx

```powershell
node cli.js cert --domain uipath-alb.localhost --san localhost,127.0.0.1 --format pem --days 180 --out ./out/lab-tls
```

Tên chính tự có trong SAN. Thêm `--san` nhiều lần hoặc dùng dấu phẩy. Đầu vào là tên DNS hoặc IP, không kèm port. Ví dụ `https://uipath-alb.localhost:19444` dùng `--domain uipath-alb.localhost`. Không cấp wildcard.

| Định dạng | File đầu ra | Cách dùng |
| --- | --- | --- |
| Mọi định dạng | `ca.cer`, `certificate.json` | CA công khai dạng DER, thông tin SAN, ngày hết hạn và dấu vân tay. |
| `pem` | `ca.pem`, `server.pem`, `server.key.pem`, `haproxy.pem` | Nginx dùng cert và khóa tách riêng. HAProxy dùng file ghép `haproxy.pem`. |
| `cer` | `server.cer`, `server.key.pem` | Chứng thư máy chủ dạng DER. Khóa riêng nằm trong file PEM riêng. |
| `pfx` | `server.pfx` | Gói PKCS#12 có cert máy chủ, khóa riêng và CA công khai. Dùng cho IIS hoặc Kestrel. |
| `--save-ca-key` | `ca.key.pem` | Khóa CA được mã hóa bằng mật khẩu để cấp thêm cert. |

Mặc định CLI tạo một CA riêng cho lần cấp này rồi xóa các file tạm. Nếu muốn nhiều cert cùng được tin cậy bởi một CA, dùng `--save-ca-key` ngay từ lần đầu. Thư mục `--out` phải là thư mục mới. Nếu bỏ qua, CLI tạo thư mục riêng dưới `out/`.

**Giữ kín file khóa và PFX.** `server.key.pem` và `haproxy.pem` chứa khóa máy chủ không mã hóa. Chỉ phân phối chứng thư CA công khai cho các máy cần tin cậy. Đối chiếu dấu vân tay CA trước khi import vào Trusted Root. Nếu chạy với HAProxy, không cần cấp quyền IIS đọc khóa của HAProxy.

### CER hoặc PFX

Các ví dụ nhập mật khẩu dùng PowerShell 7. Không đặt giá trị mật khẩu trực tiếp trên dòng lệnh.

```powershell
node cli.js cert --domain orch.example.org --format cer --out ./out/cer

$env:UIPATH_PFX_PASSWORD = Read-Host 'Mật khẩu PFX' -MaskInput
try {
  node cli.js cert --domain orch.example.org --format pfx --bits 3072 --out ./out/iis
} finally {
  Remove-Item Env:UIPATH_PFX_PASSWORD
}
```

Để xuất cả ba định dạng trong cùng một lần, dùng `--format pem,cer,pfx`. Các file sẽ dùng chung cert máy chủ và cùng CA. Có thể chỉ định `--pfx-password-env TEN_BIEN` hoặc `--pfx-password-file <file>`. File mật khẩu là UTF-8 một dòng.

### Dùng chung CA cho hai tên miền

```powershell
$env:UIPATH_CA_PASSWORD = Read-Host 'Mật khẩu bảo vệ khóa CA' -MaskInput
try {
  node cli.js cert --domain a.example.org --ca-name "UiPath Dev Root" --save-ca-key --out ./out/first
  node cli.js cert --domain b.example.org --ca-cert ./out/first/ca.cer --ca-key ./out/first/ca.key.pem --out ./out/second
} finally {
  Remove-Item Env:UIPATH_CA_PASSWORD
}
```

Hỗ trợ root CA tự ký dạng PEM/DER với khóa PEM tương ứng và thời hạn đủ cho cert mới. Dùng `--ca-password-env` hoặc `--ca-password-file` nếu cần. Khóa CA không được xuất lại khi dùng CA có sẵn. Nếu trước đây chỉ lưu cert công khai của CA thì không thể ký thêm bằng CA đó.

## 2. Thay domain trong SQL Server

Lệnh này giới hạn thay đổi trong hai bảng mà [UiPath 2023.4 hướng dẫn khi đổi URL](https://docs.uipath.com/orchestrator/standalone/2023.4/installation-guide/changing-the-orchestrator-identity-server-url).

| Bảng | Cột |
| --- | --- |
| `identity.ClientRedirectUris` | `RedirectUri` |
| `identity.ClientPostLogoutRedirectUris` | `PostLogoutRedirectUri` |

**Đây là thao tác thay thế cho tất cả client có URL khớp.** Có thể bao gồm Orchestrator, Swagger, Portal và client tùy chỉnh. Domain cũ sẽ mất các callback tương ứng. Kiểm tra từng dòng xem trước. Ở máy lab đã đổi sang `uipath-alb.localhost:19444`, chạy lại theo chiều cũ sang mới có thể báo 0 dòng.

### Xem trước

```powershell
$env:UIPATH_SQL_SERVER = 'localhost'
$env:UIPATH_SQL_PORT = '1433'
$env:UIPATH_SQL_DATABASE = 'UiPath'
$env:UIPATH_SQL_USER = 'dboperator'
$env:UIPATH_SQL_PASSWORD = Read-Host 'Mật khẩu SQL' -MaskInput

node cli.js domain --from desktop-e3pmat2 --to uipath-alb.localhost:19444 --trust-server-certificate --dry-run
```

Thay `dboperator` bằng tài khoản được cấp quyền. Tham số `--server`, `--port`, `--database` và `--user` ưu tiên hơn biến môi trường. Mật khẩu lấy từ `UIPATH_SQL_PASSWORD`, `--password-env TEN_BIEN` hoặc `--password-file <file>`. Kết nối SQL dùng TLS. Chỉ thêm `--trust-server-certificate` khi đã xác minh SQL Server trong lab với cert tự ký. Cờ này tác động đến xác minh cert SQL Server, không thay đổi TLS của UiPath.

- `--from old.example.org --to new.example.org:19444` thay cả HTTP và HTTPS, giữ nguyên giao thức.
- `--from https://old.example.org --to https://new.example.org` chỉ chọn HTTPS. Hai đối số phải cùng kiểu. URL gốc không kèm path ngoài `/`.
- Khớp đúng host và port. `old.example.org` không khớp `old.example.org:443`, `sub.old.example.org` hay `old.example.org.evil.example`.
- Giữ nguyên đường dẫn, chữ hoa/thường của path, dấu gạch cuối, query và fragment. Không thay chuỗi trong tham số URL.
- Xem trước không backup hay ghi dữ liệu. CLI ẩn query và fragment khỏi bản tóm tắt trên console.

### Áp dụng sau khi kiểm tra

Ví dụ cho SQL Server Linux trong Docker, với thư mục dữ liệu gắn volume bền vững.

```powershell
node cli.js domain --from desktop-e3pmat2 --to uipath-alb.localhost:19444 --trust-server-certificate --apply --backup-dir /var/opt/mssql/data --out ./out/change-01
Remove-Item Env:UIPATH_SQL_PASSWORD
```

Ví dụ chỉ thay HTTPS trên SQL Server Windows với kết nối TLS có chứng thư được tin cậy, mật khẩu qua file.

```powershell
node cli.js domain --server sql.example.org --port 1433 --database UiPath --user dboperator --password-file C:\Private\sql.password --from https://old.example.org --to https://new.example.org --backup-dir D:\SqlBackups --out ./out/change-02 --apply
```

`--backup-dir` là thư mục **trên máy SQL Server**, phải có sẵn và cho phép dịch vụ SQL ghi. Nếu bỏ qua, CLI dùng `InstanceDefaultBackupPath` khi SQL Server cung cấp giá trị này. Mỗi lần dùng tên `.bak` duy nhất. Với Docker, chọn thư mục gắn volume. CLI không tự tải bản sao ra máy khách.

`--out` là thư mục **trên máy chạy CLI**. Giữ kín thư mục này vì bản kế hoạch và SQL hoàn tác có URL đầy đủ. Tài khoản cần đọc được hai bảng và có quyền cập nhật, backup, xác minh bản sao. Cần compatibility level từ 130 để dùng `OPENJSON`. Không dùng với schema khác khi chưa kiểm tra.

1. Đọc và kiểm tra danh sách thay đổi. Không có dòng khớp thì kết thúc mà không ghi DB.
2. Lưu `plan.json` và `rollback.sql`. Backup full `COPY_ONLY` có `CHECKSUM`. Kiểm tra bằng `RESTORE VERIFYONLY` và `RESTORE HEADERONLY`. Bản sao không đạt thì dừng trước khi UPDATE.
3. Lưu `backup.json` có đường dẫn, GUID và kích thước. Đọc lại các dòng trước khi ghi để phát hiện thay đổi trong lúc backup.
4. Ghi cả hai bảng trong một transaction, kiểm tra Id, ClientId, giá trị cũ, số dòng, trùng lặp và kết quả. Lỗi trong transaction sẽ rollback cả hai bảng.
5. Đọc lại và so sánh từng dòng. Thành công tạo `result.json`. Nếu mất kết nối lúc commit, kiểm tra DB và hồ sơ trước khi chạy lại. `VERIFYONLY` không thay cho việc diễn tập restore.

### Hoàn tác và kiểm tra UI

Mở `rollback.sql` trong SSMS ở đúng instance và DB gốc, tắt SQLCMD mode, kiểm tra nội dung rồi chạy. Script chỉ đảo ngược các dòng của lần đổi tương ứng và dừng nếu một giá trị đã thay đổi. Không restore toàn DB chỉ để hoàn tác callback. Khi cần khôi phục toàn bộ, dùng bản `.bak` trong `backup.json` theo quy trình khôi phục của hệ thống.

Kiểm tra lại URL công khai, `IdentityServer.Integration.Authority`, issuer và DNS theo deployment. CLI không cập nhật các mục này. Sau đó mở trình duyệt và thử đăng nhập, vào dashboard và đăng xuất.

## Kiểm thử mã nguồn

```powershell
npm test
npm run test:sql
```

`npm test` kiểm tra CLI, cert và quy tắc chọn URL. `npm run test:sql` yêu cầu Docker và image `mcr.microsoft.com/mssql/server:2022-latest` có sẵn theo điều khoản SQL Server Developer. Bài test tạo SQL Server tạm trên cổng loopback ngẫu nhiên, dùng dữ liệu mẫu, kiểm tra backup, cập nhật, xung đột và hoàn tác rồi gỡ container. Không sử dụng thông tin kết nối UiPath thật.
