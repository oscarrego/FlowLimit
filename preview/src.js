import './style.css';

const navIcons = {
  processes: '<svg viewBox="0 0 20 20"><rect x="3" y="3" width="5" height="5"/><rect x="12" y="3" width="5" height="5"/><rect x="3" y="12" width="5" height="5"/><rect x="12" y="12" width="5" height="5"/></svg>',
  themes: '<svg viewBox="0 0 20 20"><path d="M10 2.5a7.5 7.5 0 1 0 0 15h1.2a1.7 1.7 0 0 0 1.2-2.9 1.2 1.2 0 0 1 .9-2h1A3.2 3.2 0 0 0 17.5 9.4 7.5 7.5 0 0 0 10 2.5Z"/><circle cx="6.5" cy="9" r=".8"/><circle cx="9" cy="5.8" r=".8"/><circle cx="13" cy="6.5" r=".8"/></svg>',
  view: '<svg viewBox="0 0 20 20"><path d="M7 5h10M7 10h10M7 15h10"/><circle cx="3.5" cy="5" r=".8"/><circle cx="3.5" cy="10" r=".8"/><circle cx="3.5" cy="15" r=".8"/></svg>',
  about: '<svg viewBox="0 0 20 20"><circle cx="10" cy="10" r="7.3"/><path d="M10 9v5"/><circle cx="10" cy="6.2" r=".7"/></svg>',
  more: '<svg viewBox="0 0 20 20"><circle cx="4" cy="10" r="1.3"/><circle cx="10" cy="10" r="1.3"/><circle cx="16" cy="10" r="1.3"/></svg>',
  settings: '<svg viewBox="0 0 20 20"><circle cx="10" cy="10" r="6.4"/><circle cx="10" cy="10" r="2.5"/><path d="M10 1.5v2M10 16.5v2M1.5 10h2M16.5 10h2M4 4l1.4 1.4M14.6 14.6 16 16M16 4l-1.4 1.4M5.4 14.6 4 16"/></svg>',
};

const rows = [
  ['brave', 'Brave Browser', '13', '1.2 KB/s', '0 B/s', '461.19 MB', 'Dn 1.46 MB/s'],
  ['node', 'Node.js', '1', '72 B/s', '61 B/s', '144.8 KB', '—'],
  ['windows', 'System', '6', '878 B/s', '0 B/s', '878 B', '—'],
  ['windows', 'Desktop Window Manager', '3', '0 B/s', '0 B/s', '0 B', '—'],
  ['windows', 'Task Manager', '2', '0 B/s', '0 B/s', '0 B', '—'],
  ['windows', 'Throttle', '0', '0 B/s', '0 B/s', '4.8 KB', '—'],
  ['generic', 'lsass.exe', '2', '0 B/s', '0 B/s', '0 B', '—'],
  ['generic', 'spoolsv.exe', '2', '0 B/s', '0 B/s', '0 B', '—'],
  ['generic', 'Unknown', '0', '0 B/s', '0 B', '18.9 KB', '—'],
  ['generic', 'chatgpt.exe', '8', '0 B/s', '0 B/s', '246.4 KB', '—'],
];

document.querySelector('#app').innerHTML = `
  <main class="window">
    <header class="titlebar"><span class="app-icon">⇵</span><strong>Throttle</strong><div class="window-actions"><span>−</span><span class="disabled">□</span><span>×</span></div></header>
    <div class="layout">
      <nav class="sidebar"><button class="nav-item selected"><span class="nav-icon">${navIcons.processes}</span><span>Processes</span></button><div class="nav-separator"></div><button class="nav-item menu"><span class="nav-icon">${navIcons.themes}</span><span>Themes</span></button><button class="nav-item menu"><span class="nav-icon">${navIcons.view}</span><span>View</span></button><button class="nav-item menu"><span class="nav-icon">${navIcons.about}</span><span>About</span></button><button class="nav-item menu"><span class="nav-icon">${navIcons.more}</span><span>More</span></button><div class="sidebar-bottom"><small>Version 0.2.3</small><button class="nav-item menu"><span class="nav-icon">${navIcons.settings}</span><span>Settings</span></button></div></nav>
      <section class="main">
        <header class="summary"><div class="device"><strong>Acer Nitro AN515-56</strong><small>Windows 11 · 24H2</small></div><div class="metrics"><div class="metric"><small>DOWNLOAD</small><b class="down">14.5 KB/s</b></div><div class="metric"><small>UPLOAD</small><b class="up">2.9 KB/s</b></div><div class="metric"><small>PROCESSES</small><b>21</b></div></div></header>
        <section class="toolbar"><input class="search" placeholder="Filter processes (Ctrl+F)"/><button class="filter active">Active</button><span class="count">21 processes</span></section>
        <section class="content"><div class="table-wrap"><table><thead><tr><th>Process</th><th>Flows</th><th>Down　⌄</th><th>Up</th><th>Total down</th><th>Rule</th></tr></thead><tbody>${rows.map((r, i) => `<tr class="${i % 2 ? 'stripe' : ''} ${i === 0 ? 'selected' : ''}"><td><span class="process-icon ${r[0]}">${r[0] === 'brave' ? 'B' : r[0] === 'node' ? '⬡' : '▣'}</span><span class="name">${r[1]}</span></td><td>${r[2]}</td><td class="down">${r[3]}</td><td class="up">${r[4]}</td><td>${r[5]}</td><td class="rule">${r[6] === '—' ? '<span class="muted">—</span>' : r[6]}</td></tr>`).join('')}</tbody></table></div>
          <aside class="details"><div class="detail-heading"><span class="process-icon brave">B</span><h2>Brave Browser</h2></div><p class="path">C:\\Program Files\\BraveSoftware\\Brave-Browser\\Application\\brave.exe</p><hr/><dl><dt>PID</dt><dd>2244</dd><dt>Flows</dt><dd>13</dd><dt>Download</dt><dd class="down">1.2 KB/s</dd><dt>Upload</dt><dd class="up">0 B/s</dd><dt>Total down</dt><dd>461.19 MB</dd><dt>Total up</dt><dd>24.26 MB</dd><dt>Rule</dt><dd>Dn 1.46 MB/s</dd></dl><hr/><div class="history-title">History (per second)</div><svg class="history" viewBox="0 0 300 100" preserveAspectRatio="none"><defs><linearGradient id="down-fill" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="#59d2bb" stop-opacity=".42"/><stop offset="1" stop-color="#59d2bb" stop-opacity=".02"/></linearGradient></defs><path d="M0 94 L18 92 L25 58 L32 92 L74 90 L90 86 L100 91 L112 84 L120 90 L136 15 L142 90 L180 92 L202 88 L210 91 L236 85 L244 91 L270 88 L280 92 L300 90 L300 100 L0 100Z" fill="url(#down-fill)"/><path d="M0 94 L18 92 L25 58 L32 92 L74 90 L90 86 L100 91 L112 84 L120 90 L136 15 L142 90 L180 92 L202 88 L210 91 L236 85 L244 91 L270 88 L280 92 L300 90" fill="none" stroke="#59d2bb" stroke-width="2"/><path d="M0 96 L26 95 L38 92 L51 95 L88 93 L102 94 L140 91 L155 93 L211 94 L233 89 L240 93 L270 92 L300 95 L300 100 L0 100Z" fill="#62b5f1" fill-opacity=".24"/><path d="M0 96 L26 95 L38 92 L51 95 L88 93 L102 94 L140 91 L155 93 L211 94 L233 89 L240 93 L270 92 L300 95" fill="none" stroke="#62b5f1" stroke-width="1.5"/></svg><div class="actions"><button>↓ Set download limit…</button><button>↑ Set upload limit…</button></div></aside>
        </section>
      </section>
    </div>
  </main><p class="caption">Vite browser preview · Windows Task Manager inspired layout</p>`;

document.querySelector('.search').addEventListener('input', (event) => {
  const query = event.target.value.toLowerCase();
  document.querySelectorAll('tbody tr').forEach((row) => { row.hidden = !row.textContent.toLowerCase().includes(query); });
});
document.querySelector('.filter').addEventListener('click', (event) => event.currentTarget.classList.toggle('active'));
