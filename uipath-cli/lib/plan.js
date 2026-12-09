import {hostname, integer, required} from './common.js';

function origin(value, label) {
  const m = /^(?:(https?):\/\/)?([^:/?#\\@\s]+)(?::([0-9]+))?\/?$/i.exec(required(value, label));
  if (!m) throw Error(`${label} cần host[:port] hoặc URL gốc HTTP(S), không kèm đường dẫn, user hay query.`);
  const host = hostname(m[2]);
  const port = m[3] ? ':' + integer(m[3], label + ' port', 65535) : '';
  return {protocol:m[1]?.toLowerCase(), authority:host + port};
}

export function mapping(from, to) {
  const a = origin(from, '--from'), b = origin(to, '--to');
  if (!!a.protocol !== !!b.protocol) throw Error('Dùng cùng kiểu host[:port] hoặc URL gốc cho --from và --to.');
  if (a.protocol === b.protocol && a.authority === b.authority) throw Error('Nguồn và đích giống nhau.');
  return {a,b};
}

export function plan(rows, {a,b}) {
  const changes = [];
  const seen = new Map();
  for (const {kind,id,client,uri} of rows) {
    if (!['login','logout'].includes(kind) || !Number.isInteger(id) || !Number.isInteger(client) || typeof uri !== 'string') {
      throw Error('Schema callback không đúng kiểu dữ liệu UiPath 23.4.');
    }
    const m = /^(https?):\/\/([^/?#]+)([\s\S]*)$/i.exec(uri);
    const match = m && m[2].toLowerCase() === a.authority && (!a.protocol || a.protocol === m[1].toLowerCase());
    const next = match ? `${b.protocol ?? m[1]}://${b.authority}${m[3]}` : uri;
    const key = JSON.stringify([kind,client,next]);
    if (seen.has(key) && (match || seen.get(key))) throw Error(`Trùng URL đích cho client ${client} (${kind}). Dừng trước khi ghi.`);
    seen.set(key, Boolean(match));
    if (match) changes.push({kind,id,client,previous:uri,target:next});
  }
  return changes;
}

export function backupFile(dir, uuid) {
  if (!dir || !/^(?:\/|[a-z]:[\\/]|\\\\[^\\]+\\)/i.test(dir) ||
      /[\x00-\x1f]/.test(dir) || dir.split(/[\\/]/).includes('..')) {
    throw Error('Cần --backup-dir là đường dẫn tuyệt đối trên máy SQL Server.');
  }
  const sep = dir.startsWith('/') ? '/' : '\\';
  const path = dir.replace(/[\\/]+$/,'') + sep + 'UiPath-callbacks-' + uuid + '.bak';
  if (path.length > 259) throw Error('Đường dẫn backup quá dài cho SQL Server.');
  return path;
}
