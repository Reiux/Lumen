const invoke = window.__TAURI__ ? window.__TAURI__.core.invoke : async () => {};

let isUninstallMode = false;
let startedInUninstallMode = false;
let isInstalledState = false;
let isUpdateState = false;
let currentInstallOp = 'install'; // 'install' | 'update' | 'repair' | 'uninstall'
let isOperationRunning = false;
let isLaunching = false;
let launchOriginScreen = null;
let lastErrorKind = 'install'; // 'install' | 'update' | 'repair' | 'uninstall' | 'launch'
let appName = "Lumen";
let installedVersion = "";
let currentVersion = "";
let installedTargetDir = "";

function formatDisplayVer(ver) {
  const cleaned = (ver || '').trim().replace(/^v/i, '');
  return cleaned ? `v${cleaned}` : 'v2.2.0';
}

function setButtonLabel(btn, text) {
  if (!btn) return;
  const lbl = btn.querySelector('.btn-label');
  if (lbl) {
    lbl.textContent = text;
  } else {
    btn.textContent = text;
  }
}

function setBodyMode(mode) {
  document.body.classList.remove(
    'mode-fresh',
    'mode-update',
    'mode-installed',
    'mode-uninstall',
    'mode-installing',
    'mode-complete',
    'mode-launching'
  );
  if (mode) document.body.classList.add(`mode-${mode}`);
  const pill = document.getElementById('titlebarModePill');
  if (!pill) return;
  if (mode === 'update') pill.textContent = 'Update';
  else if (mode === 'installed') pill.textContent = 'Installed';
  else if (mode === 'uninstall') pill.textContent = 'Uninstall';
  else if (mode === 'installing') {
    if (currentInstallOp === 'uninstall' || isUninstallMode) pill.textContent = 'Removing';
    else if (currentInstallOp === 'repair') pill.textContent = 'Repairing';
    else if (currentInstallOp === 'update' || isUpdateState) pill.textContent = 'Updating';
    else pill.textContent = 'Installing';
  } else if (mode === 'complete') pill.textContent = isUninstallMode ? 'Removed' : 'Ready';
  else if (mode === 'launching') pill.textContent = 'Launching';
  else pill.textContent = 'Setup';
}

function setInstallingIcon(kind) {
  const svg = document.getElementById('installingBadgeIcon');
  if (!svg) return;
  if (kind === 'uninstall') {
    svg.innerHTML = '<polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/>';
  } else if (kind === 'update' || kind === 'repair') {
    svg.innerHTML = '<polyline points="23 4 23 10 17 10"/><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"/>';
  } else {
    svg.innerHTML = '<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>';
  }
}

function waitForPaint() {
  return new Promise((resolve) => {
    requestAnimationFrame(() => requestAnimationFrame(resolve));
  });
}

// Window controls
document.getElementById('btnMinimize').addEventListener('click', () => invoke('minimize_installer'));
document.getElementById('btnClose').addEventListener('click', () => invoke('close_installer'));

// Enable smooth native window dragging on non-interactive areas
document.addEventListener('mousedown', (e) => {
  if (e.buttons === 1) {
    if (!e.target.closest('button, input, label, a, .custom-drawer, .bottom-actions, .install-error-box')) {
      invoke('start_dragging');
    }
  }
});

// Drawer toggle
const screenWelcome = document.getElementById('screenWelcome');
const btnToggleCustom = document.getElementById('btnToggleCustom');
const btnToggleCustomInstalled = document.getElementById('btnToggleCustomInstalled');
const btnToggleCustomUpdate = document.getElementById('btnToggleCustomUpdate');
const customDrawer = document.getElementById('customDrawer');

function syncCustomizeButtons(isOpen) {
  const label = isOpen ? "Hide options" : "Customize";
  [btnToggleCustom, btnToggleCustomInstalled, btnToggleCustomUpdate].forEach((btn) => {
    if (!btn) return;
    setButtonLabel(btn, label);
    btn.classList.toggle('is-selected', isOpen);
    btn.setAttribute('aria-expanded', String(isOpen));
  });
  if (screenWelcome) {
    screenWelcome.classList.toggle('drawer-expanded', isOpen);
  }
}

function toggleCustomDrawer() {
  const isOpen = customDrawer.classList.toggle('expanded');
  syncCustomizeButtons(isOpen);
}

if (btnToggleCustom) btnToggleCustom.addEventListener('click', toggleCustomDrawer);
if (btnToggleCustomInstalled) btnToggleCustomInstalled.addEventListener('click', toggleCustomDrawer);
if (btnToggleCustomUpdate) btnToggleCustomUpdate.addEventListener('click', toggleCustomDrawer);

// M3 Expressive state-layer ripple for interactive buttons
document.addEventListener('pointerdown', (e) => {
  const btn = e.target.closest('.btn-m3-primary, .btn-m3-tonal, .btn-m3-danger, .btn-m3-danger-tonal, .btn-browse');
  if (!btn) return;
  const rect = btn.getBoundingClientRect();
  const circle = document.createElement('span');
  const d = Math.max(rect.width, rect.height);
  circle.style.width = circle.style.height = `${d}px`;
  circle.style.left = `${e.clientX - rect.left - d / 2}px`;
  circle.style.top = `${e.clientY - rect.top - d / 2}px`;
  circle.classList.add('m3-ripple');
  btn.appendChild(circle);
  setTimeout(() => circle.remove(), 520);
});

// M3 Expressive screen transition helper
function transitionScreens(fromEl, toEl, onMidpoint) {
  fromEl.classList.add('m3-screen-exit');
  document.body.classList.add('installing-active');
  setTimeout(() => {
    fromEl.style.display = 'none';
    fromEl.classList.remove('m3-screen-exit');
    toEl.style.display = 'flex';
    toEl.classList.add('m3-screen-enter');
    if (onMidpoint) onMidpoint();
    setTimeout(() => {
      toEl.classList.remove('m3-screen-enter');
    }, 550);
  }, 160);
}

// Browse Directory
document.getElementById('btnBrowse').addEventListener('click', async () => {
  try {
    const selected = await invoke('pick_directory');
    if (selected) {
      document.getElementById('installPathInput').value = selected;
    }
  } catch (err) {
    console.error("Failed to pick directory:", err);
  }
});

function switchToUninstallUI() {
  isUninstallMode = true;
  setBodyMode('uninstall');
  document.getElementById('windowTitle').textContent = `Uninstall ${appName}`;
  document.getElementById('heroTitle').textContent = `Uninstall ${appName}?`;
  document.getElementById('heroSubtitle').textContent = `This removes ${appName} and its shortcuts from your computer.`;

  customDrawer.classList.remove('expanded');
  syncCustomizeButtons(false);

  document.getElementById('normalActions').style.display = 'none';
  document.getElementById('installedActions').style.display = 'none';
  document.getElementById('updateActions').style.display = 'none';

  const purgeBox = document.getElementById('uninstallOptions');
  purgeBox.style.display = 'block';
  purgeBox.classList.remove('m3-shared-axis-enter');
  void purgeBox.offsetWidth;
  purgeBox.classList.add('m3-shared-axis-enter');

  const uActions = document.getElementById('uninstallActions');
  uActions.style.display = 'flex';
  uActions.classList.remove('m3-shared-axis-enter');
  void uActions.offsetWidth;
  uActions.classList.add('m3-shared-axis-enter');
}

function switchToInstalledUI() {
  isUninstallMode = false;
  setBodyMode('installed');
  document.getElementById('windowTitle').textContent = `${appName} Setup`;
  const heroTitle = document.getElementById('heroTitle');
  heroTitle.textContent = `${appName} `;
  const instSpan = document.createElement('span');
  instSpan.className = 'version-tag';
  instSpan.textContent = 'Installed';
  heroTitle.appendChild(instSpan);
  const instVerClean = installedVersion ? formatDisplayVer(installedVersion) : '';
  document.getElementById('heroSubtitle').textContent = instVerClean
    ? `${appName} ${instVerClean} is already installed on this computer.`
    : `${appName} is already installed on this computer.`;

  customDrawer.classList.remove('expanded');
  syncCustomizeButtons(false);

  document.getElementById('uninstallOptions').style.display = 'none';
  document.getElementById('uninstallActions').style.display = 'none';
  document.getElementById('normalActions').style.display = 'none';
  document.getElementById('updateActions').style.display = 'none';

  const instActions = document.getElementById('installedActions');
  instActions.style.display = 'flex';
  instActions.classList.remove('m3-shared-axis-enter');
  void instActions.offsetWidth;
  instActions.classList.add('m3-shared-axis-enter');
}

function switchToFreshInstallUI() {
  isUninstallMode = false;
  setBodyMode('fresh');
  document.getElementById('windowTitle').textContent = `${appName} Setup`;
  const heroTitle = document.getElementById('heroTitle');
  heroTitle.textContent = `${appName} `;
  const verSpan = document.createElement('span');
  verSpan.className = 'version-tag';
  verSpan.textContent = formatDisplayVer(currentVersion);
  heroTitle.appendChild(verSpan);
  document.getElementById('heroSubtitle').textContent = "Unofficial desktop app for Google Photos.";

  customDrawer.classList.remove('expanded');
  syncCustomizeButtons(false);

  document.getElementById('uninstallOptions').style.display = 'none';
  document.getElementById('uninstallActions').style.display = 'none';
  document.getElementById('installedActions').style.display = 'none';
  document.getElementById('updateActions').style.display = 'none';

  const normActions = document.getElementById('normalActions');
  normActions.style.display = 'flex';
  normActions.classList.remove('m3-shared-axis-enter');
  void normActions.offsetWidth;
  normActions.classList.add('m3-shared-axis-enter');
}

function switchToUpdateUI(installedVer, curVer) {
  isUninstallMode = false;
  setBodyMode('update');
  document.getElementById('windowTitle').textContent = `${appName} Update`;
  const targetVer = formatDisplayVer(curVer || currentVersion);
  const fromVer = installedVer ? formatDisplayVer(installedVer) : '';
  const tagText = fromVer ? `From ${fromVer}` : "Update ready";
  const heroTitle = document.getElementById('heroTitle');
  heroTitle.textContent = `${appName} `;
  const span = document.createElement('span');
  span.className = 'version-tag';
  span.textContent = tagText;
  heroTitle.appendChild(span);
  document.getElementById('heroSubtitle').textContent = fromVer
    ? `Replace ${fromVer} with ${targetVer}. Your settings stay intact.`
    : `An older version of ${appName} is installed. Update to ${targetVer} and keep your settings.`;

  customDrawer.classList.remove('expanded');
  syncCustomizeButtons(false);

  document.getElementById('uninstallOptions').style.display = 'none';
  document.getElementById('uninstallActions').style.display = 'none';
  document.getElementById('normalActions').style.display = 'none';
  document.getElementById('installedActions').style.display = 'none';

  const updActions = document.getElementById('updateActions');
  updActions.style.display = 'flex';
  updActions.classList.remove('m3-shared-axis-enter');
  void updActions.offsetWidth;
  updActions.classList.add('m3-shared-axis-enter');
}

// Launching flow: paint the dedicated Launching screen before spawning the app
async function startLaunchFlow(fromEl) {
  if (isLaunching) return;
  isLaunching = true;

  const screenLaunching = document.getElementById('screenLaunching');
  const screenInstalling = document.getElementById('screenInstalling');
  const origin = fromEl || document.getElementById('screenComplete');
  if (origin && origin !== screenInstalling) {
    launchOriginScreen = origin;
  }

  const launchingTitle = document.getElementById('launchingTitle');
  const launchingSub = document.getElementById('launchingSubtitle');
  if (launchingTitle) launchingTitle.textContent = `Launching ${appName}`;
  if (launchingSub) launchingSub.textContent = 'Starting the app now. This window will close in a moment.';
  const progressEl = screenLaunching ? screenLaunching.querySelector('[role="progressbar"]') : null;
  if (progressEl) progressEl.setAttribute('aria-label', `Launching ${appName}`);

  const startTime = performance.now();

  await new Promise((resolve) => {
    transitionScreens(origin, screenLaunching, () => {
      document.body.classList.remove('install-error');
      document.getElementById('windowTitle').textContent = `${appName} Setup`;
      setBodyMode('launching');
      resolve();
    });
  });

  // Ensure the Launching screen has painted before invoking launch_app
  await waitForPaint();

  try {
    await invoke('launch_app', { targetDir: installedTargetDir });
    const elapsed = performance.now() - startTime;
    const minVisibleMs = 950;
    if (elapsed < minVisibleMs) {
      await new Promise((r) => setTimeout(r, minVisibleMs - elapsed));
    }
    await invoke('close_installer');
  } catch (err) {
    isLaunching = false;
    transitionScreens(
      screenLaunching,
      screenInstalling,
      () => {
        showProgressError(err, 'launch');
      }
    );
  }
}

// Initialize
async function init() {
  try {
    const info = await invoke('get_setup_info');
    appName = info.app_name || (info.is_dev ? "Lumen Dev" : "Lumen");
    document.title = `${appName} Setup`;
    const startupLbl = document.getElementById('startupLaunchLabel');
    if (startupLbl) startupLbl.textContent = `Start ${appName} on startup`;
    const launchExistingBtn = document.getElementById('btnLaunchExisting');
    setButtonLabel(launchExistingBtn, `Launch ${appName}`);
    const finishLaunchLbl = document.getElementById('finishLaunchLabel');
    if (finishLaunchLbl) finishLaunchLbl.textContent = `Launch ${appName}`;
    const completeTitle = document.getElementById('completeTitle');
    if (completeTitle) completeTitle.textContent = `${appName} is installed`;
    const completeSub = document.getElementById('completeSubtitle');
    if (completeSub) completeSub.textContent = 'You can open it now or close this window and launch it later.';
    const launchingTitle = document.getElementById('launchingTitle');
    if (launchingTitle) launchingTitle.textContent = `Launching ${appName}`;

    startedInUninstallMode = !!info.is_uninstall;
    isUninstallMode = startedInUninstallMode;
    isInstalledState = info.is_installed;
    isUpdateState = info.is_update;
    installedVersion = info.installed_version || "";
    currentVersion = info.current_version || "";
    installedTargetDir = info.default_path;

    if (info.config_path) {
      const configLabel = document.getElementById('configPathLabel');
      if (configLabel) configLabel.textContent = info.config_path;
    }

    if (isUninstallMode) {
      switchToUninstallUI();
    } else if (info.is_update) {
      document.getElementById('installPathInput').value = info.default_path;
      switchToUpdateUI(info.installed_version, info.current_version);
    } else if (info.is_installed) {
      document.getElementById('installPathInput').value = info.default_path;
      switchToInstalledUI();
    } else {
      document.getElementById('installPathInput').value = info.default_path;
      switchToFreshInstallUI();
    }
  } catch (err) {
    console.error("Init error:", err);
  } finally {
    await invoke('show_window');
  }
}

// Installed Actions handlers
document.getElementById('btnLaunchExisting').addEventListener('click', () => {
  if (isOperationRunning) return;
  startLaunchFlow(document.getElementById('screenWelcome'));
});

document.getElementById('btnRepair').addEventListener('click', () => {
  if (isOperationRunning) return;
  isOperationRunning = true;

  const desktopShortcut = document.getElementById('chkDesktopShortcut').checked;
  const launchOnStartup = document.getElementById('chkStartupLaunch').checked;
  const customPath = document.getElementById('installPathInput').value;
  const targetDir = (customPath && customPath.trim()) ? customPath.trim() : installedTargetDir;
  currentInstallOp = 'repair';

  transitionScreens(
    document.getElementById('screenWelcome'),
    document.getElementById('screenInstalling'),
    () => {
      setBodyMode('installing');
      setInstallingIcon('repair');
      document.getElementById('installingTitle').textContent = `Repairing ${appName}`;
      document.getElementById('installingSubtitle').textContent = "Reinstalling app files...";
      performInstall(targetDir, desktopShortcut, launchOnStartup, 'repair');
    }
  );
});

// Uninstall Screen handlers
document.getElementById('btnGoUninstall').addEventListener('click', () => {
  if (isOperationRunning) return;
  switchToUninstallUI();
});

document.getElementById('btnGoUninstallFromUpdate').addEventListener('click', () => {
  if (isOperationRunning) return;
  switchToUninstallUI();
});

document.getElementById('btnCancelUninstall').addEventListener('click', () => {
  if (isOperationRunning) return;
  if (startedInUninstallMode) {
    invoke('close_installer');
  } else if (isUpdateState) {
    switchToUpdateUI(installedVersion, currentVersion);
  } else if (isInstalledState) {
    switchToInstalledUI();
  } else {
    invoke('close_installer');
  }
});

document.getElementById('btnConfirmUninstall').addEventListener('click', () => {
  if (isOperationRunning) return;
  isOperationRunning = true;
  executeUninstallFlow();
});

function executeUninstallFlow() {
  const purge = document.getElementById('chkPurgeConfig') ? document.getElementById('chkPurgeConfig').checked : false;
  currentInstallOp = 'uninstall';

  transitionScreens(
    document.getElementById('screenWelcome'),
    document.getElementById('screenInstalling'),
    () => {
      setBodyMode('installing');
      if (isUninstallMode) document.body.classList.add('mode-uninstall');
      setInstallingIcon('uninstall');
      document.getElementById('installingTitle').textContent = `Removing ${appName}`;
      document.getElementById('installingSubtitle').textContent = "Removing shortcuts...";
      performUninstall(purge);
    }
  );
}

// Error Box handlers
function showProgressError(err, kind) {
  isOperationRunning = false;
  if (typeof kind === 'boolean') {
    lastErrorKind = kind ? 'uninstall' : currentInstallOp;
  } else {
    lastErrorKind = kind || currentInstallOp || 'install';
  }
  document.body.classList.add('install-error');
  const progressWrapper = document.getElementById('progressWrapper');
  if (progressWrapper) progressWrapper.style.display = 'none';

  const pill = document.getElementById('titlebarModePill');
  if (pill) pill.textContent = 'Error';

  const titleEl = document.getElementById('installingTitle');
  const subEl = document.getElementById('installingSubtitle');
  const errTitle = document.getElementById('installErrorTitle');
  const retryBtn = document.getElementById('btnRetryInstall');
  const errBox = document.getElementById('installErrorBox');
  const errText = document.getElementById('installErrorText');

  if (lastErrorKind === 'uninstall') {
    document.getElementById('windowTitle').textContent = `Uninstall ${appName}`;
    if (titleEl) titleEl.textContent = `Could not remove ${appName}`;
    if (subEl) subEl.textContent = "Could not remove all files.";
    if (errTitle) errTitle.textContent = `Could not remove ${appName}`;
    if (retryBtn) retryBtn.style.display = 'none';
  } else if (lastErrorKind === 'launch') {
    document.getElementById('windowTitle').textContent = `${appName} Setup`;
    if (titleEl) titleEl.textContent = `Could not open ${appName}`;
    if (subEl) subEl.textContent = "Could not start the app.";
    if (errTitle) errTitle.textContent = `Could not open ${appName}`;
    if (retryBtn) retryBtn.style.display = 'inline-flex';
  } else if (lastErrorKind === 'update') {
    document.getElementById('windowTitle').textContent = `${appName} Update`;
    if (titleEl) titleEl.textContent = `Could not update ${appName}`;
    if (subEl) subEl.textContent = "Could not finish updating files.";
    if (errTitle) errTitle.textContent = `Could not update ${appName}`;
    if (retryBtn) retryBtn.style.display = 'inline-flex';
  } else if (lastErrorKind === 'repair') {
    document.getElementById('windowTitle').textContent = `${appName} Setup`;
    if (titleEl) titleEl.textContent = `Could not repair ${appName}`;
    if (subEl) subEl.textContent = "Could not finish repairing files.";
    if (errTitle) errTitle.textContent = `Could not repair ${appName}`;
    if (retryBtn) retryBtn.style.display = 'inline-flex';
  } else {
    document.getElementById('windowTitle').textContent = `${appName} Setup`;
    if (titleEl) titleEl.textContent = `Could not install ${appName}`;
    if (subEl) subEl.textContent = "Could not finish installing files.";
    if (errTitle) errTitle.textContent = `Could not install ${appName}`;
    if (retryBtn) retryBtn.style.display = 'inline-flex';
  }
  if (errText) errText.textContent = String(err || "Something went wrong.");
  if (errBox) errBox.style.display = 'flex';
}

document.getElementById('btnBackFromError').addEventListener('click', () => {
  document.body.classList.remove('install-error');
  document.getElementById('installErrorBox').style.display = 'none';
  document.getElementById('progressWrapper').style.display = 'flex';

  if (lastErrorKind === 'launch' && launchOriginScreen === document.getElementById('screenComplete')) {
    transitionScreens(
      document.getElementById('screenInstalling'),
      document.getElementById('screenComplete'),
      () => {
        document.body.classList.remove('installing-active');
        setBodyMode('complete');
      }
    );
    return;
  }

  transitionScreens(
    document.getElementById('screenInstalling'),
    document.getElementById('screenWelcome'),
    () => {
      document.body.classList.remove('installing-active');
      if (lastErrorKind === 'uninstall') {
        setBodyMode('uninstall');
      } else if (isUpdateState) {
        setBodyMode('update');
      } else if (isInstalledState) {
        setBodyMode('installed');
      } else {
        setBodyMode('fresh');
      }
      if (lastErrorKind !== 'uninstall' && lastErrorKind !== 'launch' && customDrawer && !customDrawer.classList.contains('expanded')) {
        toggleCustomDrawer();
      }
    }
  );
});

document.getElementById('btnRetryInstall').addEventListener('click', async () => {
  if (lastErrorKind === 'launch') {
    document.body.classList.remove('install-error');
    document.getElementById('installErrorBox').style.display = 'none';
    document.getElementById('progressWrapper').style.display = 'flex';
    startLaunchFlow(document.getElementById('screenInstalling'));
    return;
  }

  if (isOperationRunning) return;
  isOperationRunning = true;

  document.body.classList.remove('install-error');
  document.getElementById('installErrorBox').style.display = 'none';
  document.getElementById('progressWrapper').style.display = 'flex';
  setBodyMode('installing');
  if (currentInstallOp === 'update') {
    setInstallingIcon('update');
    document.getElementById('installingTitle').textContent = `Updating ${appName}`;
    document.getElementById('installingSubtitle').textContent = "Replacing old files...";
  } else if (currentInstallOp === 'repair') {
    setInstallingIcon('repair');
    document.getElementById('installingTitle').textContent = `Repairing ${appName}`;
    document.getElementById('installingSubtitle').textContent = "Reinstalling app files...";
  } else {
    setInstallingIcon('install');
    document.getElementById('installingTitle').textContent = `Installing ${appName}`;
    document.getElementById('installingSubtitle').textContent = "Unpacking files...";
  }
  const targetDir = document.getElementById('installPathInput').value || installedTargetDir;
  const desktopShortcut = document.getElementById('chkDesktopShortcut').checked;
  const launchOnStartup = document.getElementById('chkStartupLaunch').checked;
  await performInstall(targetDir, desktopShortcut, launchOnStartup, currentInstallOp);
});

document.getElementById('btnCancelInstall').addEventListener('click', () => {
  invoke('close_installer');
});

// Main install button click (Fresh Setup)
document.getElementById('btnMainInstall').addEventListener('click', () => {
  if (isOperationRunning) return;
  isOperationRunning = true;

  const targetDir = document.getElementById('installPathInput').value || installedTargetDir;
  installedTargetDir = targetDir;
  const desktopShortcut = document.getElementById('chkDesktopShortcut').checked;
  const launchOnStartup = document.getElementById('chkStartupLaunch').checked;
  currentInstallOp = 'install';

  transitionScreens(
    document.getElementById('screenWelcome'),
    document.getElementById('screenInstalling'),
    () => {
      setBodyMode('installing');
      setInstallingIcon('install');
      document.getElementById('installingTitle').textContent = `Installing ${appName}`;
      document.getElementById('installingSubtitle').textContent = "Unpacking files...";
      performInstall(targetDir, desktopShortcut, launchOnStartup, 'install');
    }
  );
});

// Main update button click (Update Mode)
document.getElementById('btnMainUpdate').addEventListener('click', () => {
  if (isOperationRunning) return;
  isOperationRunning = true;

  const targetDir = document.getElementById('installPathInput').value || installedTargetDir;
  installedTargetDir = targetDir;
  const desktopShortcut = document.getElementById('chkDesktopShortcut').checked;
  const launchOnStartup = document.getElementById('chkStartupLaunch').checked;
  currentInstallOp = 'update';

  transitionScreens(
    document.getElementById('screenWelcome'),
    document.getElementById('screenInstalling'),
    () => {
      setBodyMode('installing');
      setInstallingIcon('update');
      document.getElementById('installingTitle').textContent = `Updating ${appName}`;
      document.getElementById('installingSubtitle').textContent = "Replacing old files...";
      performInstall(targetDir, desktopShortcut, launchOnStartup, 'update');
    }
  );
});

// Update the Wavy Progress Bar
function setProgress(pct, statusText) {
  if (statusText) {
    document.getElementById('installingSubtitle').textContent = statusText;
  }
  const clamped = Math.max(0, Math.min(100, pct));
  const wrapper = document.getElementById('progressWrapper');
  if (wrapper) {
    wrapper.style.setProperty('--progress-pct', clamped + "%");
    wrapper.style.setProperty('--track-gap', clamped > 0 && clamped < 100 ? "6px" : "0px");
  }
  const fill = document.getElementById('wavyFill');
  if (fill) {
    fill.style.width = clamped + "%";
  }
  document.getElementById('progressPercentLabel').textContent = pct + "%";
}

async function performInstall(targetDir, createShortcut, launchOnStartup, opKind) {
  const op = opKind || (isUpdateState ? 'update' : 'install');
  currentInstallOp = op;
  installedTargetDir = targetDir;
  document.body.classList.remove('install-error');
  const errBox = document.getElementById('installErrorBox');
  if (errBox) errBox.style.display = 'none';
  const progressWrapper = document.getElementById('progressWrapper');
  if (progressWrapper) progressWrapper.style.display = 'flex';
  const startMsg = op === 'update'
    ? "Replacing old files..."
    : (op === 'repair' ? "Reinstalling app files..." : "Unpacking files...");
  setProgress(25, startMsg);
  try {
    await invoke('start_install', {
      targetDir,
      createDesktopShortcut: createShortcut,
      launchOnStartup: Boolean(launchOnStartup),
      launchAfter: false // handled by Finish button
    });

    setProgress(75, "Setting up shortcuts...");

    setTimeout(() => {
      const finishMsg = op === 'update'
        ? "Finishing update..."
        : (op === 'repair' ? "Finishing repair..." : "Wrapping up...");
      setProgress(100, finishMsg);
      setTimeout(() => {
        transitionScreens(
          document.getElementById('screenInstalling'),
          document.getElementById('screenComplete'),
          () => {
            isOperationRunning = false;
            document.body.classList.remove('installing-active');
            setBodyMode('complete');
            const finishWrap = document.getElementById('finishLaunchWrapper');
            if (finishWrap) finishWrap.style.display = 'inline-flex';
            const finishBtn = document.getElementById('btnFinishAction');
            setButtonLabel(finishBtn, "Finish");

            if (op === 'update') {
              document.getElementById('completeTitle').textContent = `${appName} is up to date`;
              const verText = currentVersion ? formatDisplayVer(currentVersion) : '';
              document.getElementById('completeSubtitle').textContent = verText
                ? `You are now on ${verText}, and your settings are still in place.`
                : 'Your files are up to date, and your settings are still in place.';
            } else if (op === 'repair') {
              document.getElementById('completeTitle').textContent = `${appName} is repaired`;
              document.getElementById('completeSubtitle').textContent = 'Your app files and shortcuts are back in place.';
            } else {
              document.getElementById('completeTitle').textContent = `${appName} is installed`;
              document.getElementById('completeSubtitle').textContent = 'You can open it now or close this window and launch it later.';
            }
          }
        );

        const finishBtn = document.getElementById('btnFinishAction');
        finishBtn.onclick = async () => {
          const shouldLaunch = document.getElementById('chkFinishLaunch').checked;
          if (shouldLaunch) {
            startLaunchFlow(document.getElementById('screenComplete'));
          } else {
            await invoke('close_installer');
          }
        };
      }, 600);
    }, 600);

  } catch (err) {
    isOperationRunning = false;
    showProgressError(err, op);
  }
}

async function performUninstall(purgeConfig) {
  currentInstallOp = 'uninstall';
  document.body.classList.remove('install-error');
  const errBox = document.getElementById('installErrorBox');
  if (errBox) errBox.style.display = 'none';
  const progressWrapper = document.getElementById('progressWrapper');
  if (progressWrapper) progressWrapper.style.display = 'flex';
  setProgress(35, "Removing shortcuts...");
  try {
    await invoke('start_uninstall', { purgeConfig });
    setProgress(75, "Deleting app files...");

    setTimeout(() => {
      setProgress(100, "All done");
      setTimeout(() => {
        transitionScreens(
          document.getElementById('screenInstalling'),
          document.getElementById('screenComplete'),
          () => {
            isOperationRunning = false;
            document.body.classList.remove('installing-active');
            setBodyMode('complete');
            document.body.classList.add('mode-uninstall');
            document.getElementById('completeTitle').textContent = `${appName} was removed`;
            document.getElementById('completeSubtitle').textContent = purgeConfig
              ? `${appName} and its saved settings were removed from this computer.`
              : `${appName} is no longer installed on this computer.`;
            document.getElementById('finishLaunchWrapper').style.display = 'none';

            const finishBtn = document.getElementById('btnFinishAction');
            setButtonLabel(finishBtn, "Close");
            finishBtn.onclick = () => invoke('close_installer');
          }
        );
      }, 600);
    }, 600);

  } catch (err) {
    isOperationRunning = false;
    showProgressError(err, 'uninstall');
  }
}

init();
