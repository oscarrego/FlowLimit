import './style.css';

const icon = `<span class="app-icon"><i>↓</i><b>↑</b></span>`;
const processes = [
  ['Throttle', '1', '0 B/s', '0 B/s', '0 B', ''],
  ['gamebar.exe', '1', '6.2 KB/s', '1.6 KB/s', '6.2 KB', ''],
  ['System', '6', '878 B/s', '0 B/s', '878 B', ''],
  ['brave.exe', '11', '2.8 MB/s', '240 KB/s', '84.3 MB', ''],
  ['lsass.exe', '2', '0 B/s', '0 B/s', '0 B', ''],
  ['chatgpt.exe', '8', '0 B/s', '254 B/s', '0 B', ''],
  ['svchost.exe', '11', '0 B/s', '254 B/s', '0 B', ''],
  ['steam.exe', '3', '0 B/s', '0 B/s', '0 B', 'Dn 3 MB/s'],
  ['OneDrive.exe', '4', '0 B/s', '0 B/s', '0 B', ''],
  ['Unknown', '0', '0 B/s', '204 B/s', '0 B', ''],
];

document.querySelector('#app').innerHTML = `
  <main class="window">
    <header class="titlebar">${icon}<strong>Throttle</strong><div class="window-actions"><span>−</span><span class="disabled">□</span><span>×</span></div></header>
    <nav class="menubar"><span>File</span><span class="active">Settings</span><span>Themes</span><span>View</span><span>Help</span></nav>
    <section class="summary"><span class="brand">Throttle</span><span class="down">Down 2.8 MB/s</span><span class="up">Up 240 KB/s</span><span class="process-count">10 processes</span></section>
    <section class="chart" aria-label="Live network traffic chart"><div class="grid"></div><div class="chart-labels"><span>3 MB/s</span><span>1.5 MB/s</span><span>0</span></div><svg viewBox="0 0 940 122" preserveAspectRatio="none"><path class="fill" d="M0 105 L35 98 70 101 105 72 140 86 175 90 210 50 245 79 280 70 315 85 350 39 385 74 420 66 455 77 490 44 525 70 560 59 595 76 630 48 665 65 700 71 735 46 770 63 805 58 840 73 875 35 910 56 940 50 L940 122 L0 122Z"/><path class="line" d="M0 105 L35 98 70 101 105 72 140 86 175 90 210 50 245 79 280 70 315 85 350 39 385 74 420 66 455 77 490 44 525 70 560 59 595 76 630 48 665 65 700 71 735 46 770 63 805 58 840 73 875 35 910 56 940 50"/><path class="upload" d="M0 114 L35 112 70 115 105 106 140 110 175 112 210 99 245 109 280 111 315 108 350 101 385 108 420 103 455 111 490 105 525 110 560 107 595 113 630 104 665 109 700 112 735 103 770 108 805 106 840 111 875 100 910 108 940 104"/></svg><div class="legend"><span><i class="dot down-dot"></i>Down</span><span><i class="dot up-dot"></i>Up</span></div></section>
    <section class="content"><div class="process-panel"><div class="filters"><input placeholder="Filter processes (Ctrl+F)"/><button>Active</button></div><div class="table-scroll"><table><thead><tr><th>Process</th><th>Flows</th><th>Down　⌄</th><th>Up</th><th>Total down</th><th>Rule</th></tr></thead><tbody>${processes.map((p, i) => `<tr class="${i % 2 ? 'stripe' : ''} ${i === 7 ? 'selected' : ''}"><td>${i === 0 ? icon : '<span class="process-icon">▣</span>'}${p[0]}</td><td>${p[1]}</td><td class="down">${p[2]}</td><td class="up">${p[3]}</td><td>${p[4]}</td><td class="rule">${p[5]}</td></tr>`).join('')}</tbody></table></div></div>
      <aside class="details"><h2>steam.exe</h2><p class="path">C:\Program Files (x86)\Steam\steam.exe</p><hr/><dl><dt>PID</dt><dd>8420</dd><dt>Flows</dt><dd>3</dd><dt>Download</dt><dd class="down">0 B/s</dd><dt>Upload</dt><dd class="up">0 B/s</dd><dt>Total down</dt><dd>18.2 GB</dd><dt>Rule</dt><dd>Dn 3 MB/s</dd></dl><hr/><div class="history-title">History (per second)</div><div class="mini-chart"><span></span><span></span><span></span><span></span><span></span><span></span><span></span><span></span><span></span><span></span></div><button class="limit">Set download limit…</button></aside>
    </section>
  </main><p class="caption">Browser preview · fixed-size desktop layout</p>`;

document.querySelector('.filters input').addEventListener('input', (event) => {
  const term = event.target.value.toLowerCase();
  document.querySelectorAll('tbody tr').forEach((row) => { row.hidden = !row.textContent.toLowerCase().includes(term); });
});
