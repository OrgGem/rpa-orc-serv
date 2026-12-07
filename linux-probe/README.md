# UiPath Orchestrator 23.4.0 trên Docker Linux

Image `local/uipath-orchestrator:23.4.0-linux-lab` chạy Orchestrator, Identity Server, Webhooks và Resource Catalog trong một container `linux/amd64`. Database thử nghiệm `UiPathLinuxLab_234` nằm trên SQL Server 2022 hiện có trong container `mssql-mssql-1`. Tài khoản ứng dụng có quyền `db_owner` trong database thử nghiệm.

## Chuẩn bị sau khi clone

1. Vào thư mục `linux-probe`. Build image bằng `python build.py` từ bản cài UiPath Orchestrator 23.4.0 hoặc nạp image đã xuất bằng `docker load -i <đường-dẫn-tới-image.tar>`.
2. Chuẩn bị database đã khởi tạo và thư mục cấu hình riêng của cùng deployment. Orchestrator cần `orchestrator.config`, `identity.json`, `catalog.json`, `webhooks.json`, chứng thư TLS và khóa ký khớp với Identity. Nếu đã có seed và bộ credential của lab trên Windows, chạy `./Configure-LocalLab.ps1 -LabDirectory <thư-mục-lab>` bằng PowerShell 7 để tạo bốn file cấu hình.
3. Chép `.env.example` thành `.env`. Đặt `UIPATH_LAB_CONFIG` trỏ tới thư mục cấu hình riêng và `UIPATH_SQL_NETWORK` trỏ tới mạng Docker kết nối được SQL Server. Mẫu mặc định dùng Nginx độc lập. Làm theo mục **Nginx độc lập trên host hiện tại** để chuẩn bị chứng thư, tạo mạng proxy và chạy cả hai project.

## Dùng AWS ALB và Route 53

Dùng riêng [compose.alb.yaml](compose.alb.yaml) và [alb.env.example](alb.env.example) cho Docker host phía sau ALB. File Compose này chạy một service ứng dụng từ image Linux của lab. ALB sở hữu listener HTTPS và chứng thư ACM. Route 53 trỏ domain tới ALB.

### File và volume trên Docker host

Trên máy Windows hiện tại, nguồn cấu hình là `%LOCALAPPDATA%\UiPathLinuxLab\23.4\config`. Compose mount một thư mục `UIPATH_LAB_CONFIG` với quyền ghi cho bước khởi tạo. Với deployment mới, chuẩn bị bốn file XML/JSON và database đã seed tương ứng. Ví dụ dưới đây là thư mục sau lần chạy đầu:

```text
/srv/uipath/config/
├── orchestrator.config
├── identity.json
├── catalog.json
├── webhooks.json
├── backend-tls.pfx
├── backend-tls.password
├── backend-ca.pem
├── identity-signing.pfx
├── identity-signing.password
├── identity-signing.pem
└── settings.env              # tùy chọn
```

Mỗi lần start, [script khởi tạo](init-alb.py) kiểm tra từng bộ chứng thư. Khi chưa có bộ nào cho một mục đích, script tạo bộ đó. Khi đã có PFX, script kiểm tra mật khẩu, khóa riêng và chứng thư rồi dùng lại. Nếu thiếu mật khẩu hoặc bộ TLS chỉ còn một phần, startup báo tên file cần khôi phục. Nếu chỉ thiếu PEM công khai của Identity, script xuất lại từ PFX.

CA backend được đăng ký bằng `update-ca-certificates` trong **Linux container** trước khi chạy UiPath. Kestrel dùng PFX có SAN `UIPATH_UPSTREAM_TLS_NAME` (mặc định `orchestrator`), `localhost` và `127.0.0.1`. Identity dùng PFX riêng để ký token. TLS phía trình duyệt dùng chứng thư ACM của listener ALB.

Khi chuyển deployment cũ, chép bộ chứng thư cùng bốn file cấu hình qua kênh riêng. Script tự nhập từ `backend-tls/` và `identity-signing/` khi chúng còn nằm trong thư mục cấu hình. Nó chép khóa sang tên phẳng và giữ bản nguồn để triển khai cũ tiếp tục dùng được. Nếu hai thư mục cũ nằm ngoài thư mục mount, chép `tls.pfx` và `pfx-password` của mỗi bộ theo tên phẳng ở trên, cùng `ca.pem` của backend thành `backend-ca.pem`. Mang theo khóa ký cũ để Identity tiếp tục ký bằng cùng danh tính.

| Nguồn | Cách ứng dụng sử dụng |
| --- | --- |
| Bốn file cấu hình | Bản nguồn nằm trong thư mục riêng chỉ bước khởi tạo truy cập. UiPath đọc bản chép trong RAM và áp dụng override từ `settings.env` vào cấu hình runtime. |
| PFX và mật khẩu | File mới trên Linux được tạo với quyền `0600`. Bước khởi tạo dùng quyền root trong container để ghi chứng thư và đăng ký CA, rồi hạ xuống UID/GID `65534:65534` trước khi chạy dịch vụ. |
| Named volume `uipath-linux-lab_app-data` | Đọc/ghi tại `/var/lib/uipath`, chứa `storage/` và `.aspnet/`. Khi chuyển host, khôi phục cả nội dung volume, kể cả file ẩn, và cấp quyền ghi cho UID 65534. |
| tmpfs tại `/run` | Chứa bản runtime của cấu hình và chứng thư. Các file phẳng trên host giữ khóa qua những lần tạo lại container. |

Thư mục cấu hình trên host cần cho phép UID chạy bước khởi tạo ghi file. Với Docker Linux mặc định, có thể dùng thư mục riêng thuộc `root` với quyền `0700`; với Docker rootless, cấp quyền tương ứng cho user chạy daemon. Tài khoản chạy Compose cần đọc được `settings.env` nếu sử dụng. Sao lưu cả file PFX, mật khẩu và các khóa mã hóa trong cấu hình. Database SQL Server được sao lưu riêng; mạng `UIPATH_SQL_NETWORK` phải kết nối được tới database đã khởi tạo.

### Áp dụng trên Docker host đích

Nếu dùng image lab cũ `cd0c7b5daa0e`, đặt `UIPATH_APP_IMAGE` thành tag của image đó và bỏ dấu `#` ở ba dòng mount script trong `compose.alb.yaml`. Để ba script cạnh file Compose. Cả hai cách đều dùng chung bind mount thư mục `UIPATH_LAB_CONFIG` cho CA và các file cấu hình.

Từ thư mục chứa Compose trên host đích, nạp image bằng `docker load -i UiPath-Orchestrator-23.4.0-linux-amd64.tar` nếu chưa có. Chép `alb.env.example` thành `alb.env`. Đặt `UIPATH_TARGET_BIND_IP` bằng IP private thực trên interface của host mà ALB truy cập được, rồi rà lại đường dẫn cấu hình, tên volume và mạng SQL. Chạy:

```bash
docker compose --env-file alb.env -f compose.alb.yaml config -q
docker compose --env-file alb.env -f compose.alb.yaml up -d --wait --wait-timeout 180
```

Trên listener `443`, chuyển `/identity` và `/identity/*` giữ nguyên path tới target HTTPS cổng host `28444` (cổng container `18444`). Các đường dẫn khác đến target HTTPS cổng `28443` (cổng container `28443`). Hai health check lần lượt là `/identity/.well-known/openid-configuration` và `/api/status`. Giới hạn hai cổng của host cho lưu lượng từ ALB.

Với `uipath.aws.gem.org`, container cần truy cập được `https://uipath.aws.gem.org/identity/.well-known/openid-configuration` và thấy issuer `https://uipath.aws.gem.org/identity`. Cập nhật client Orchestrator trong Identity để chấp nhận callback `https://uipath.aws.gem.org/oidc/login` và các post-logout URI tương ứng. Các đăng ký này nằm trong database.

## Dùng trên máy hiện tại

Mở [Orchestrator](https://localhost:18443/). Nếu màn hình hiện tổ chức `host`, nhấn **Change** rồi điền `Default`. Đăng nhập bằng `admin`. Lệnh PowerShell sau chép mật khẩu thử nghiệm vào clipboard của tài khoản Windows đã tạo lab.

```powershell
$credential = Import-Clixml "$env:LOCALAPPDATA\UiPathLinuxLab\23.4\tenantAdmin.credential.xml"
$credential.GetNetworkCredential().Password | Set-Clipboard
```

Lab dùng CA riêng. Chứng thư công khai ở `%LOCALAPPDATA%\UiPathLinuxLab\23.4\config\tls\ca.pem`. Nếu Chrome trên host báo `ERR_CERT_AUTHORITY_INVALID` hoặc Windows báo `SEC_E_UNTRUSTED_ROOT`, thực hiện bước nhập CA trong [hướng dẫn](client/README.md), sau đó mở lại `https://localhost:18443/`. Host đã có sẵn hai listener loopback.

## Nginx độc lập trên host hiện tại

Hai project dùng chung file `.env` và mạng Docker ngoài `uipath-proxy`. Project `uipath-linux-proxy` giữ chứng thư domain, publish HTTPS trên `127.0.0.1:18443` và IP Wi-Fi. Project `uipath-linux-lab` chạy ứng dụng, kết nối SQL qua mạng riêng và không publish cổng. Nginx chuyển tiếp `/identity` đến `orchestrator:18444`, các đường dẫn còn lại đến `orchestrator:28443`. Issuer hiện tại là `https://localhost:18443/identity`. Cổng công khai 18444 trong override LAN phục vụ các client cũ.

| Biến trong `.env` | Giá trị đang dùng hoặc ý nghĩa |
| --- | --- |
| `UIPATH_PUBLIC_HOST`, `UIPATH_PUBLIC_PORT`, `UIPATH_IDENTITY_PATH` | `localhost`, `18443`, `/identity`. Áp dụng cho URL công khai của Orchestrator, Identity và Catalog. |
| `UIPATH_PROXY_NETWORK`, `UIPATH_PROXY_ALIAS`, `UIPATH_UPSTREAM_HOST` | `uipath-proxy`, `uipath-edge`, `orchestrator`. Hai project tìm nhau bằng Docker DNS. |
| `UIPATH_BACKEND_ORCH_PORT`, `UIPATH_BACKEND_IDENTITY_PORT` | Cổng Kestrel nội bộ, hiện là `28443` và `18444`. |
| `UIPATH_BACKEND_TLS_DIR`, `UIPATH_UPSTREAM_TLS_NAME` | PFX của backend và tên SAN mà Nginx xác minh, hiện là `orchestrator`. Nginx chỉ mount file CA công khai của backend. |
| `UIPATH_UPSTREAM_CA_FILE`, `UIPATH_UPSTREAM_CA` | Đường dẫn tới CA của backend trên host và trong Nginx. Mặc định lần lượt là `ca.pem` trong thư mục TLS của backend và `/run/upstream-ca.pem`. |
| `UIPATH_NGINX_TLS_DIR`, `UIPATH_EDGE_CERT`, `UIPATH_EDGE_KEY` | Thư mục trên host chỉ mount vào Nginx và các đường dẫn cert/key trong container Nginx. |
| `UIPATH_PUBLIC_CA_FILE` | CA/bundle công khai xác minh chứng thư domain, dùng cho healthcheck Nginx và các kết nối đi từ UiPath. |
| `UIPATH_IDENTITY_SIGNING_DIR` | Thư mục riêng chứa `tls.pfx` và `pfx-password` để Identity ký token. Lab hiện dùng khóa ký riêng. |
| `UIPATH_BIND_IP`, `UIPATH_LAB_LAN_IP`, `UIPATH_LEGACY_IDENTITY_PORT` | Địa chỉ bind chính, IP Wi-Fi và cổng tương thích trong `compose.proxy.lan.yaml`. |

Từ thư mục `linux-probe`, áp dụng thay đổi env bằng các lệnh sau. Tạo mạng một lần bằng `docker network create uipath-proxy` trên Docker host mới. Nếu đổi `UIPATH_PROXY_NETWORK`, tạo mạng theo tên mới trước khi chạy hai project.

```powershell
docker compose -f compose.yaml -f compose.external.yaml up -d orchestrator
docker compose -f compose.proxy.yaml -f compose.proxy.lan.yaml up -d --wait --wait-timeout 180
docker compose -f compose.yaml -f compose.external.yaml ps
```

Khi chỉ cần cổng chính trên loopback, chạy project proxy với riêng `-f compose.proxy.yaml`. Khi thay nội dung template hoặc cert/key tại cùng đường dẫn, thêm `--force-recreate` cho project liên quan. File `.env` hiện tại đã chọn `compose.external.yaml` cho lệnh `docker compose up` chạy trong thư mục này.

Khi dùng một Nginx có sẵn, thêm container đó vào mạng `UIPATH_PROXY_NETWORK`, gắn CA backend read-only và dùng [template virtual host](nginx/external.conf.template) trong cấu hình Nginx. Template cần được render với các biến `UIPATH_*` như trong [Compose của proxy](compose.proxy.yaml). Giữ cert/key domain tại Nginx và đặt đường dẫn bên trong container bằng `UIPATH_EDGE_CERT` và `UIPATH_EDGE_KEY`. Dùng một proxy sở hữu cổng public. Với domain mới, cấu hình DNS cho trình duyệt và container, thêm alias domain trên mạng proxy, rồi cập nhật redirect và post-logout URI đã đăng ký trong Identity. Callback lab hiện là `https://localhost:18443/oidc/login`.

Riêng với hostname công khai `localhost`, tiến trình trong container UiPath chuyển các kết nối loopback trên `UIPATH_PUBLIC_PORT` sang `UIPATH_PROXY_ALIAS` bằng TCP. Nhờ đó cùng một issuer hoạt động trong trình duyệt và trong dịch vụ. Đặt cổng công khai khác bốn cổng backend khi dùng chế độ này. Với domain riêng, UiPath dùng DNS để đến Nginx.

Trên Linux mới, chuyển các thư mục cert của lab bằng kênh riêng nếu tiếp tục dùng cùng deployment. Khi tạo lab mới, có thể cấp cặp chứng thư thử nghiệm bằng các lệnh sau trong thư mục `linux-probe`. Thư mục đích phải trống. Script cấp CA riêng cho backend, phát hành leaf có SAN `orchestrator` và `localhost`, rồi hủy khóa ký CA tạm. PFX của Identity được tạo độc lập. Giữ lại thư mục ký Identity qua các lần cập nhật để token đã phát hành còn hiệu lực.

```bash
# UIPATH_LAB_CONFIG là đường dẫn tuyệt đối tới thư mục cấu hình riêng.
mkdir -p "$UIPATH_LAB_CONFIG/backend-tls" "$UIPATH_LAB_CONFIG/identity-signing"
for pair in backend:backend-tls signing:identity-signing; do
  docker run --rm --network none --user 0:0 \
    -v "$UIPATH_LAB_CONFIG/${pair#*:}:/output" -v "$PWD/issue-lab-cert.sh:/issue.sh:ro" \
    --entrypoint /bin/sh local/uipath-orchestrator:23.4.0-linux-lab /issue.sh "${pair%:*}" orchestrator
done
```

Đặt `UIPATH_BACKEND_TLS_DIR`, `UIPATH_IDENTITY_SIGNING_DIR` vào hai thư mục vừa cấp và `UIPATH_UPSTREAM_TLS_NAME=orchestrator`. Với PKI có sẵn, dùng PFX, file mật khẩu và CA tin cậy tương ứng. Chuyển hostname/cổng công khai hoặc đổi khóa ký có thể yêu cầu người dùng đăng nhập lại.

## Chế độ Nginx đi kèm Compose

Nginx nhận HTTPS trên cả hai cổng công khai. Cổng 18443 chuyển tới Orchestrator, cổng 18444 chuyển tới Identity và giữ nguyên đường dẫn `/identity`. Nginx kiểm tra chứng thư Kestrel bằng CA của lab và hỗ trợ WebSocket. Webhooks và Resource Catalog lắng nghe trên loopback bên trong container ứng dụng. SQL Server dùng mạng Docker hiện có `mssql_default`. Volume `uipath-linux-lab_app-data` giữ dữ liệu ứng dụng giữa các lần thay container.

Trong thư mục `linux-probe`, file [`.env.example`](.env.example) liệt kê các biến của Compose. Trên host Windows hiện tại đã có `.env` với đường dẫn cấu hình và địa chỉ Wi-Fi. Khi tạo deployment mới, chép mẫu thành `.env`, đặt `UIPATH_LAB_CONFIG` thành đường dẫn tuyệt đối tới cấu hình riêng. Compose cần phiên bản 2.30 trở lên để đọc giá trị env dạng raw.

| Biến trong `.env` | Tác dụng |
| --- | --- |
| `UIPATH_LAB_CONFIG`, `UIPATH_SQL_NETWORK` | Thư mục cấu hình gốc và mạng có SQL Server. |
| `UIPATH_APP_IMAGE`, `UIPATH_NGINX_IMAGE` | Image cho ứng dụng và proxy. |
| `UIPATH_BIND_IP`, `UIPATH_LAB_LAN_IP` | Địa chỉ bind chính (mặc định 127.0.0.1) và IP bổ sung khi dùng `compose.lan.yaml`. |
| `UIPATH_PUBLIC_HOST`, `UIPATH_ORCH_PORT`, `UIPATH_IDENTITY_PORT`, `UIPATH_IDENTITY_PATH` | Tên truy cập, hai cổng HTTPS riêng biệt và path base của Identity. Cùng bộ giá trị được dùng cho proxy, Kestrel, healthcheck và URL ứng dụng. |
| `UIPATH_NGINX_TLS_DIR`, `UIPATH_UPSTREAM_TLS_NAME` | Thư mục PEM phía trình duyệt (mặc định `nginx-tls` dưới thư mục cấu hình) và tên DNS cần khớp chứng thư Kestrel (mặc định `localhost`). |
| `UIPATH_MAX_BODY_SIZE`, `UIPATH_PROXY_TIMEOUT` | Giới hạn upload của proxy và thời gian chờ đọc/ghi upstream. Mặc định `100m` và `300s`. |
| `UIPATH_SETTINGS_ENV` | Đường dẫn file env tùy chọn cho UiPath, mặc định `./settings.env`. |

Nginx đọc `tls.crt` (chứng thư máy chủ và chuỗi trung gian nếu có), `tls.key` và `ca.pem` (CA dùng cho healthcheck) trong thư mục PEM. Trên Windows, lệnh dưới đây xuất PEM từ PFX hiện tại, giữ nguyên chứng thư đã được trình duyệt tin cậy. Chỉ cần chạy khi chuẩn bị thư mục lần đầu hoặc sau khi thay PFX.

```powershell
./Export-NginxTls.ps1 -ConfigDirectory "$env:LOCALAPPDATA\UiPathLinuxLab\23.4\config"
```

Để chạy chế độ hai cổng với Nginx cùng project, dừng project proxy độc lập nếu đang giữ các cổng này rồi dùng các lệnh sau trong thư mục `linux-probe`.

```powershell
docker compose -f compose.yaml -f compose.lan.yaml config -q
docker compose -f compose.yaml -f compose.lan.yaml up -d --wait --wait-timeout 180
docker compose -f compose.yaml -f compose.lan.yaml ps
```

Dùng riêng `-f compose.yaml` cho triển khai chỉ cần loopback. Nếu thay nội dung template Nginx hoặc file cấu hình gốc tại cùng đường dẫn, thêm `--force-recreate` vào lệnh `up` để đọc lại file. Khi đổi hostname, cổng hoặc path công khai, cập nhật DNS, chứng thư và các URL đã đăng ký của client OIDC trong Identity, gồm callback và logout của Orchestrator. Compose chỉ cập nhật file cấu hình runtime. Database lab hiện đã đăng ký URL `localhost` với hai cổng mặc định.

## Ánh xạ biến môi trường vào cấu hình UiPath

Chép các dòng cần dùng từ [settings.env.example](settings.env.example) vào `settings.env` rồi chạy lại lệnh `up` ở trên. Ví dụ dưới đây minh họa một khóa XML có dấu chấm và một giá trị boolean trong Identity.

```dotenv
ORCH__appSettings__Telemetry_DOT_Enabled=false
IDENTITY__AppSettings__AuthenticationInformationEnabled=json:true
```

| Tiền tố hoặc biến | Đích |
| --- | --- |
| `ORCH__appSettings__<key>` | Thuộc tính `value` của khóa trong `appSettings` của `UiPath.Orchestrator.dll.config`. Viết `_DOT_` cho dấu chấm trong tên khóa. |
| `ORCH__secureAppSettings__<key>` | Thuộc tính `value` trong `secureAppSettings`. |
| `ORCH__connectionStrings__<name>` | Thuộc tính `connectionString` của entry mang tên tương ứng. |
| `IDENTITY__<đường dẫn>`, `WEBHOOKS__<đường dẫn>`, `CATALOG__<đường dẫn>` | Các khóa của `appsettings.Production.json` thuộc từng dịch vụ. Kestrel trên Linux đọc JSON cho Identity. File `web.config` của IIS thuộc bản cài Windows. |
| `UIPATH_SQL_CONNECTION_STRING` | Cùng chuỗi kết nối cho ba entry XML của Orchestrator, Identity, Catalog, SQL client và ledger subscriber số 0 của Webhooks. Đặt trong `settings.env`. |

Trong đường dẫn JSON, dùng `__` giữa các cấp và chỉ số từ 0 cho phần tử mảng, ví dụ `WEBHOOKS__LedgerConfiguration__Subscribers__0__ConnectionString`. Mặc định giá trị là chuỗi. Tiền tố `json:` hỗ trợ boolean, số, mảng, object hoặc null. File env dùng giá trị nguyên văn sau dấu `=`, kể cả ký tự `$`. Với chuỗi thông thường, nhập trực tiếp giá trị, kể cả dấu cách, và bỏ cặp nháy bao ngoài.

Mỗi lần container khởi động, ứng dụng đọc bốn file cấu hình gốc, áp dụng URL và chuỗi SQL dùng chung, rồi áp dụng từng khóa theo tiền tố. Bốn file kết quả nằm trong tmpfs `/run/uipath-runtime`, quyền đọc/ghi thuộc UID 65534. Bỏ một dòng override rồi chạy lại Compose sẽ khôi phục giá trị từ lớp bên dưới. Đặt `settings.env` chứa bí mật trong thư mục riêng có giới hạn quyền và trỏ `UIPATH_SETTINGS_ENV` tới đó. Tài khoản có quyền kiểm tra container Docker có thể đọc env của nó.

## Mở bằng localhost từ máy trạm khác

Trên host này, `compose.proxy.lan.yaml` bổ sung địa chỉ Wi-Fi `192.168.8.104` bên cạnh loopback. Chứng thư TLS phía trình duyệt có SAN `localhost` và `127.0.0.1`. Proxy độc lập dùng issuer `https://localhost:18443/identity` và redirect URI của Orchestrator là `https://localhost:18443/oidc/login`.

Trên máy trạm, dùng bộ chuyển tiếp với CA công khai của deployment theo [hướng dẫn kết nối](client/README.md). URL trên trình duyệt vẫn là `https://localhost:18443/`. Đã dùng Chromium trong một container trên mạng bridge riêng để đăng nhập qua IP Wi-Fi của host, xác minh chứng thư bằng CA của lab và tải Jobs, Queues, Assets của folder `Shared`.

## Chạy image trên máy Linux x86-64

Cần file tar của image ứng dụng, thư mục `linux-probe` (gồm Compose và template trong `nginx/`), image Nginx và quyền kết nối tới database lab đã khởi tạo. Cấu hình ở `%LOCALAPPDATA%\UiPathLinuxLab\23.4\config` chứa chứng thư, khóa và mật khẩu của lab. Chuyển thư mục này qua kênh riêng. UID 65534 trong container cần đọc được bốn file gốc và thư mục `tls`. Giới hạn quyền đọc `nginx-tls/tls.key` cho tài khoản chạy Nginx master.

Compose mặc định dùng alias `mssql:1433` trên mạng Docker `mssql_default`. Nếu chuyển sang Docker host khác, cần khôi phục database lab cùng SQL login tương ứng trên SQL Server đích hoặc cấu hình `UIPATH_SQL_CONNECTION_STRING` tới instance đang chứa database. Cổng SQL trên máy Windows hiện chỉ được publish lên loopback.

```bash
docker load -i UiPath-Orchestrator-23.4.0-linux-amd64.tar
export UIPATH_LAB_CONFIG=/duong-dan-tuyet-doi/config
export UIPATH_SQL_NETWORK=mssql_default
docker compose -f compose.yaml pull nginx
docker compose -f compose.yaml up -d --pull never --wait --wait-timeout 180
```

Trong chế độ Nginx đi kèm ở ví dụ Linux trên, URL là `https://localhost:18443` và `https://localhost:18444/identity`. Để mở lab từ máy trạm trong khi giữ nguyên issuer và OAuth redirect URI, có thể chuyển tiếp cả hai cổng qua SSH.

```bash
ssh -N -L 18443:127.0.0.1:18443 -L 18444:127.0.0.1:18444 user@linux-host
```

## Cách build và phạm vi kiểm thử

Từ máy có bản cài 23.4.0, chạy `python build.py` trong thư mục này. Script lấy các DLL ứng dụng theo manifest `.deps.json`, tài nguyên giao diện web và file mô tả API Webhooks. Bốn ứng dụng gốc đều được publish cho `win-x64` và cấu hình IIS in-process. Image dùng ASP.NET Core Linux 6.0.36 và Kestrel. Bản Windows của SqlClient gây lỗi SNI hoặc Windows Registry khi mở kết nối SQL trên Linux. Bước build thay hai provider SQL bằng bản Unix cùng package và phiên bản, rồi kiểm tra SHA-256 của gói NuGet.

`Configure-LocalLab.ps1` tái tạo file cấu hình runtime từ bộ khóa và kết quả seed của lab đã tạo. Mật khẩu quản trị SQL lấy từ `D:\.local.env` chỉ được dùng lúc cấp database và SQL login. Khi chạy ứng dụng, bốn dịch vụ dùng login riêng `UiPathLinuxLab_234_app`.

Healthcheck kiểm tra `/api/status` của Orchestrator, OIDC discovery của Identity, `/swagger/index.html` của Webhooks và `/health` của Resource Catalog. Đã đăng nhập tổ chức `Default` bằng Chrome và mở trang Home của folder `Shared`. Kiểm thử API đổi authorization code lấy access token bằng PKCE và gọi `GET /odata/Jobs` trong folder đó, nhận HTTP 200 và danh sách rỗng. Lab chưa có Robot, process đã phát hành hay license runtime để chạy một job thực tế. Chrome ghi nhận cảnh báo Content Security Policy khi nhấn **Change** trên màn hình chọn tổ chức. Thao tác chuyển tổ chức và đăng nhập vẫn hoàn tất.

Với Nginx đứng trước Kestrel, Chrome trên Windows đã xác thực TLS, đăng nhập tổ chức `Default`, mở folder `Shared` và tải Jobs, Queues, Assets. Thao tác refresh Jobs trả HTTP 200. Một client trên mạng bridge khác cũng đã kiểm tra TLS và nhận HTTP 200 khi truy cập hai cổng qua địa chỉ Wi-Fi của host, dùng tên chứng thư `localhost`.

Với hai project độc lập, Chrome trên host đã đăng nhập và mở Jobs, Queues, Assets của folder Shared. Toàn bộ request tới lab trong phiên này dùng `https://localhost:18443`. Kiểm thử từ proxy nhận HTTP 200 với đúng CA backend và lỗi xác minh TLS khi dùng CA phía trình duyệt thay thế.

File `UiPath-Orchestrator-23.4.0-linux-amd64.tar` chứa image ứng dụng, kích thước 306.359.296 byte. SHA-256 là `c8aa13c11369ad0bf3057942c458dc28d6225dc858b243daaf08916d5815a20f`.

UiPath công bố Windows Server và IIS cho Standalone 2023.4. Triển khai Linux được hãng tài liệu hóa dùng Automation Suite. [Yêu cầu Standalone 2023.4](https://docs.uipath.com/orchestrator/standalone/2023.4/installation-guide/orchestrator-software-requirements) · [Automation Suite trên Linux](https://docs.uipath.com/automation-suite/automation-suite/2023.4/installation-guide/automation-suite-overview)
