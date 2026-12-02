import './style.css';

const processes = [
  ['●', 'Steam Client WebHelper', '5', '2.84 MB/s', '184 KB/s', '1.62 GB', 'Dn 3 MB/s'],
  ['◉', 'Brave Browser', '8', '1.16 MB/s', '62 KB/s', '824 MB', '—'],
  ['◈', 'Discord', '3', '82 KB/s', '24 KB/s', '315 MB', '—'],
  ['▣', 'OneDrive', '2', '0 B/s', '0 B/s', '2.04 GB', 'Up 1 MB/s'],
  ['◌', 'System', '4', '16 KB/s', '8 KB/s', '48 MB', '—'],
  ['▤', 'Windows Update', '1', '0 B/s', '0 B/s', '226 MB', '—'],
];

document.querySelector('#app').innerHTML = `
  <main class="window">
    <header class="titlebar">
      <div class="brand"><span class="app-icon">↕</span><span>Throttle</span></div>
      <div class="window-actions"><button aria-label="Minimize">−</button><button aria-label="Close">×</button></div>
    </header>
    <nav class="menubar"><span>File</span><span>Settings</span><span>Themes</span><span>View</span><span>Help</span><span class="version">LIVE MONITOR</span></nav>
    <section class="summary">
      <div><span class="eyebrow">DOWNLOAD</span><strong class="down">4.10 <small>MB/s</small></strong></div>
      <div><span class="eyebrow">UPLOAD</span><strong class="up">278 <small>KB/s</small></strong></div>
      <div class="summary-right"><span class="live-dot"></span> 6 processes</div>
    </section>
    <section class="chart" aria-label="Network activity chart">
      <div class="chart-labels"><span>5 MB/s</span><span>3 MB/s</span><span>1 MB/s</span><span>0</span></div>
      <svg viewBox="0 0 900 145" preserveAspectRatio="none" role="img" aria-label="Download and upload rates over time">
        <defs><linearGradient id="fill" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="#41d9bd" stop-opacity=".2"/><stop offset="1" stop-color="#41d9bd" stop-opacity="0"/></linearGradient></defs>
        <path class="area" d="M0 110 C80 98 110 65 180 72 S280 95 350 57 S460 65 520 38 S640 64 700 34 S820 52 900 22 V145 H0Z"/>
        <path class="line down-line" d="M0 110 C80 98 110 65 180 72 S280 95 350 57 S460 65 520 38 S640 64 700 34 S820 52 900 22"/>
        <path class="line up-line" d="M0 132 C90 132 130 122 210 127 S340 133 410 124 S550 129 630 121 S800 130 900 119"/>
      </svg>
    </section>
    <section class="toolbar"><label class="search"><span>⌕</span><input placeholder="Filter processes" /></label><button class="filter active">Active</button><span class="hint">Right-click a process to set a limit</span></section>
    <section class="table-wrap"><table><thead><tr><th>PROCESS</th><th>FLOWS</th><th>DOWNLOAD</th><th>UPLOAD</th><th>TOTAL DOWN</th><th>RULE</th></tr></thead><tbody>${processes.map(([icon, name, flows, down, up, total, rule]) => `<tr><td><span class="process-icon">${icon}</span>${name}</td><td>${flows}</td><td class="down">${down}</td><td class="up">${up}</td><td>${total}</td><td>${rule === '—' ? '<span class="muted">—</span>' : `<span class="rule">${rule}</span>`}</td></tr>`).join('')}</tbody></table></section>
    <footer><span><i class="live-dot"></i> Traffic shaping active</span><span>Updated just now</span></footer>
  </main>`;

document.querySelector('.filter').addEventListener('click', (event) => event.currentTarget.classList.toggle('active'));
document.querySelector('.search input').addEventListener('input', (event) => {
  const query = event.target.value.toLowerCase();
  document.querySelectorAll('tbody tr').forEach(row => { row.hidden = !row.textContent.toLowerCase().includes(query); });
});
