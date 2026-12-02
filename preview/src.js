import './style.css';

const rows = [
  ['brave', 'Brave Browser', '13', '1.2 KB/s', '0 B/s', '461.19 MB', 'Dn 1.46 MB/s'],
  ['node', 'Node.js', '1', '72 B/s', '61 B/s', '144.8 KB', '—'],
  ['windows', 'System', '6', '878 B/s', '0 B/s', '878 B', '—'],
  ['windows', 'Desktop Window Manager', '3', '0 B/s', '0 B/s', '0 B', '—'],
  ['windows', 'Task Manager', '2', '0 B/s', '0 B/s', '0 B', '—'],
  ['windows', 'Throttle', '0', '0 B/s', '0 B/s', '4.8 KB', '—'],
  ['generic', 'lsass.exe', '2', '0 B/s', '0 B/s', '0 B', '—'],
  ['generic', 'spoolsv.exe', '2', '0 B/s', '0 B/s', '0 B', '—'],
  ['generic', 'Unknown', '0', '0 B/s', '0 B/s', '18.9 KB', '—'],
  ['generic', 'chatgpt.exe', '8', '0 B/s', '0 B/s', '246.4 KB', '—'],
];

document.querySelector('#app').innerHTML = `
  <main class="window">
    <header class="titlebar"><span class="app-icon"><b>↓</b><i>↑</i></span><strong>Throttle</strong><div class="window-actions"><span>−</span><span class="disabled">□</span><span>×</span></div></header>
    <nav class="menubar"><span>File</span><span>Settings</span><span>Themes</span><span>View</span><span>Help</span></nav>
    <section class="toolbar"><input class="search" placeholder="Filter processes (Ctrl+F)"/><button class="filter">Active</button><span class="count">21 processes</span></section>
    <section class="content"><div class="table-wrap"><table><thead><tr><th>Process</th><th>Flows</th><th>Down　⌄</th><th>Up</th><th>Total down</th><th>Rule</th></tr></thead><tbody>${rows.map((r, i) => `<tr class="${i % 2 ? 'stripe' : ''} ${i === 0 ? 'selected' : ''}"><td><span class="process-icon ${r[0]}">${r[0] === 'brave' ? 'B' : r[0] === 'node' ? '⬡' : '▣'}</span><span class="name">${r[1]}</span></td><td>${r[2]}</td><td class="down">${r[3]}</td><td class="up">${r[4]}</td><td>${r[5]}</td><td class="rule">${r[6] === '—' ? '<span class="muted">—</span>' : r[6]}</td></tr>`).join('')}</tbody></table></div>
      <aside class="details"><div class="detail-heading"><span class="process-icon brave">B</span><h2>Brave Browser</h2></div><p class="path">C:\\Program Files\\BraveSoftware\\Brave-Browser\\Application\\brave.exe</p><hr/><dl><dt>PID</dt><dd>2244</dd><dt>Flows</dt><dd>13</dd><dt>Download</dt><dd class="down">1.2 KB/s</dd><dt>Upload</dt><dd class="up">0 B/s</dd><dt>Total down</dt><dd>461.19 MB</dd><dt>Total up</dt><dd>24.26 MB</dd><dt>Rule</dt><dd>Dn 1.46 MB/s</dd></dl><hr/><div class="actions"><button>Set download limit…</button><button>Set upload limit…</button></div></aside>
    </section>
  </main><p class="caption">Vite browser preview · compact process list</p>`;

document.querySelector('.search').addEventListener('input', (event) => {
  const query = event.target.value.toLowerCase();
  document.querySelectorAll('tbody tr').forEach((row) => { row.hidden = !row.textContent.toLowerCase().includes(query); });
});
document.querySelector('.filter').addEventListener('click', (event) => event.currentTarget.classList.toggle('active'));
