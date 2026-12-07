# Mở UiPath bằng localhost trên máy trạm khác

Trên máy Windows đang chạy Docker, mở trực tiếp [Orchestrator](https://localhost:18443/). Trên máy trạm khác trong cùng mạng, mở terminal tại thư mục chứa `forward.py`. Script dùng Python 3.8 trở lên. Lấy CA công khai của deployment từ quản trị viên lab, lưu ở dạng DER với tên `uipath-lab-ca.cer` bên cạnh script. Nếu nhận được `ca.pem`, có thể chuyển sang DER bằng `openssl x509 -in ca.pem -outform DER -out uipath-lab-ca.cer`.

1. Kiểm tra đường truyền, tên trên chứng thư và phản hồi HTTPS của hai dịch vụ.

   ```text
   python forward.py 192.168.8.104 --check
   ```

   Cả hai dòng phải có `TLS verified, HTTP/1.1 200 OK`. Nếu hết thời gian chờ, kiểm tra IP Wi-Fi hiện tại của Docker host, firewall và chính sách cho phép các máy trạm liên lạc với nhau. Nếu báo lỗi chứng thư sau khi lab đã thay CA, lấy CA mới từ quản trị viên lab.

2. Để Chrome hoặc Edge trên Windows tin cậy CA của lab, đối chiếu SHA-256 của `uipath-lab-ca.cer` với giá trị quản trị viên cung cấp cho chứng thư DER qua kênh tin cậy. Khi hai giá trị khớp, nhập chứng thư công khai vào kho CA của tài khoản đang dùng trình duyệt.

   ```powershell
   Get-FileHash .\uipath-lab-ca.cer -Algorithm SHA256
   certutil -user -addstore Root .\uipath-lab-ca.cer
   ```

   Với trình duyệt Linux, nhập cùng chứng thư vào kho CA mà trình duyệt sử dụng.

3. Chạy lệnh chuyển tiếp và giữ cửa sổ này mở.

   ```text
   python forward.py 192.168.8.104
   ```

4. Mở [Orchestrator](https://localhost:18443/). Nếu màn hình đang chọn `host`, nhấn **Change**, chọn tổ chức `Default` và đăng nhập bằng tài khoản lab. Hãy mở **Shared → Automations → Jobs** để kiểm tra giao diện.

Trên proxy lab hiện tại, trình duyệt dùng cổng 18443 cho cả Orchestrator và Identity (`/identity`). Cổng 18444 vẫn phục vụ client cũ. Lệnh `python forward.py 192.168.8.104 --port 18443` chỉ chuyển tiếp cổng cần cho giao diện hiện tại. Kết nối TLS đi từ trình duyệt tới Nginx. Chương trình chuyển tiếp lắng nghe trên `127.0.0.1` của máy trạm. Nhấn Ctrl+C để dừng. Nếu Wi-Fi cấp IP mới cho Docker host, cập nhật đối số IP.
