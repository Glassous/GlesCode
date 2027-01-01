function mount(commands) {
  const params = new URLSearchParams(location.search);
  const isNoFolder = !params.get('folder') && !params.get('workspace');
  const run = id => commands.executeCommand(id).catch(error => console.error(error));
  const callNative = name => (window.mygo && typeof window.mygo.call === 'function')
    ? window.mygo.call(name).catch(error => console.error(error))
    : null;
  const openFolder = () => callNative('Gles.OpenFolder') || run('workbench.action.files.openFolder');
  const openFile = () => callNative('Gles.OpenFile') || run('workbench.action.files.openFile');
  const actions = isNoFolder ? [
    [openFolder, 'folder-opened', '打开文件夹', 'Ctrl+K Ctrl+O'],
    ['workbench.action.files.newUntitledFile', 'new-file', '新建文件', 'Ctrl+N'],
    [openFile, 'go-to-file', '打开文件', 'Ctrl+O'],
    ['workbench.action.terminal.toggleTerminal', 'terminal', '切换终端', 'Ctrl+`']
  ] : [
    ['workbench.action.quickOpen', 'go-to-file', '转到文件', 'Ctrl+P'],
    ['workbench.action.findInFiles', 'search', '全局搜索', 'Ctrl+Shift+F'],
    ['workbench.view.scm', 'source-control', '查看更改', 'Ctrl+Shift+G'],
    ['workbench.action.terminal.toggleTerminal', 'terminal', '切换终端', 'Ctrl+`']
  ];
  function button([command, icon, label, shortcut]) {
    const el = document.createElement('button');
    el.type = 'button';
    el.className = 'gles-action';
    el.title = label + '  ' + shortcut;
    el.setAttribute('aria-label', label);
    const glyph = document.createElement('span');
    glyph.className = 'codicon codicon-' + icon;
    glyph.setAttribute('aria-hidden','true');
    const text = document.createElement('span');
    text.textContent = label;
    const hint = document.createElement('kbd');
    hint.textContent = shortcut;
    el.append(glyph, text, hint);
    el.onclick = () => (typeof command === 'function' ? command() : run(command));
    return el;
  }
  const container = document.querySelector('.monaco-workbench');
  if (!container) return;
  const tools = document.createElement('div');
  tools.className = 'gles-tools';
  function visibleQuickInput() {
    for (const widget of document.querySelectorAll('.quick-input-widget')) {
      const input = widget.querySelector('input');
      if (input && widget.getBoundingClientRect().height > 0) return {widget, input};
    }
    return null;
  }
  const inputValueSetter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
  let themeSwitching = false;
  function toggleTheme() {
    if (themeSwitching) return;
    // selectTheme 命令的 Promise 在选择器关闭后才返回，不能 await 它。
    // 上游 toggleLightDarkThemes 在开启自动跟随主题时只弹设置提示；这里打开主题选择器后
    // 先按名称过滤（兼容虚拟滚动列表与多扩展场景），再选中对应行。
    themeSwitching = true;
    const dark = container.classList.contains('vs-dark');
    const target = dark ? '现代浅色' : '现代深色';
    let filtered = false;
    let finished = false;
    const cleanup = closePicker => {
      if (finished) return;
      finished = true;
      clearInterval(timer);
      clearTimeout(deadline);
      if (closePicker) {
        const found = visibleQuickInput();
        found?.input.dispatchEvent(new KeyboardEvent('keydown', {
          key: 'Escape', code: 'Escape', keyCode: 27, which: 27, bubbles: true, cancelable: true
        }));
      }
      themeSwitching = false;
    };
    Promise.resolve(commands.executeCommand('workbench.action.selectTheme')).catch(() => cleanup(false));
    const timer = setInterval(() => {
      const found = visibleQuickInput();
      if (!found) return;
      if (!filtered) {
        filtered = true;
        found.input.focus();
        if (inputValueSetter) {
          inputValueSetter.call(found.input, target);
        } else {
          found.input.value = target;
        }
        found.input.dispatchEvent(new Event('input', { bubbles: true }));
        return;
      }
      const row = [...found.widget.querySelectorAll('.quick-input-list .monaco-list-row')]
        .find(r => r.textContent.includes(target) && !r.textContent.includes('安装其他'));
      if (row) {
        cleanup(false);
        const rect = row.getBoundingClientRect();
        const opts = detail => ({ bubbles: true, cancelable: true, view: window, detail, button: 0, buttons: detail ? 1 : 0, clientX: rect.left + 10, clientY: rect.top + 10 });
        const el = document.elementFromPoint(rect.left + 10, rect.top + 10) || row;
        el.dispatchEvent(new MouseEvent('mousedown', opts(1)));
        el.dispatchEvent(new MouseEvent('mouseup', opts(1)));
        el.dispatchEvent(new MouseEvent('click', opts(1)));
        el.dispatchEvent(new MouseEvent('mousedown', opts(2)));
        el.dispatchEvent(new MouseEvent('mouseup', opts(2)));
        el.dispatchEvent(new MouseEvent('click', opts(2)));
        el.dispatchEvent(new MouseEvent('dblclick', opts(2)));
      }
    }, 100);
    const deadline = setTimeout(() => cleanup(true), 4000);
  }
  const themeAction = button(['workbench.action.toggleLightDarkThemes','color-mode','切换深浅主题','深/浅色']);
  themeAction.onclick = () => toggleTheme();
  tools.append(
    button([openFolder,'folder-opened','打开文件夹','Ctrl+K Ctrl+O']),
    button(['workbench.action.toggleSidebarVisibility','layout-sidebar-left','切换侧栏','Ctrl+B']),
    button(['workbench.action.togglePanel','layout-panel','切换面板','Ctrl+J']),
    button(['workbench.action.terminal.toggleTerminal','terminal','切换终端','Ctrl+`']),
    themeAction,
    button(['workbench.action.showCommands','keyboard','命令面板','Ctrl+Shift+P'])
  );
  const title = container.querySelector('.part.titlebar .titlebar-right');
  title?.prepend(tools);
  document.documentElement.lang = 'zh-CN';

  // 启动后清理地址栏中的一次性文件打开参数，避免刷新时重复触发。
  const cleanUrl = new URL(location.href);
  if (cleanUrl.searchParams.has('payload') || cleanUrl.searchParams.has('glesopen')) {
    cleanUrl.searchParams.delete('payload');
    cleanUrl.searchParams.delete('glesopen');
    history.replaceState(null, '', cleanUrl.toString());
  }

  function decorate() {
    for (const area of container.querySelectorAll('.editor-group-watermark:not(.gles-ready)')) {
      area.classList.add('gles-ready');
      const home = document.createElement('section');
      home.className = 'gles-home';
      const name = document.createElement('h1');
      name.textContent = 'GlesCode';
      const mark = document.createElement('span');
      mark.className = 'gles-mark';
      name.prepend(mark);
      if (isNoFolder) {
        const subtitle = document.createElement('p');
        subtitle.className = 'gles-subtitle';
        subtitle.textContent = '打开项目文件夹或新建文件以开始';
        home.append(name, subtitle, ...actions.map(button));
      } else {
        home.append(name, ...actions.map(button));
      }
      area.append(home);
    }
  }
  decorate();
  // 在 MyGo 容器中，将资源管理器空状态里的“打开文件夹”按钮接到系统原生目录选择器。
  if (isNoFolder && window.mygo && typeof window.mygo.call === 'function') {
    container.addEventListener('click', ev => {
      const btn = ev.target.closest?.('.part.sidebar .welcome-view-content .monaco-button');
      if (!btn || !btn.textContent?.includes('打开文件夹')) return;
      ev.preventDefault();
      ev.stopPropagation();
      openFolder();
    }, true);
  }
  // Each split group owns its own empty state. Ignore Monaco text and terminal mutations.
  const editor = container.querySelector('.part.editor');
  if (editor) new MutationObserver(records => {
    for (const record of records) {
      if (record.target.closest('.monaco-editor')) continue;
      if ([...record.addedNodes].some(n => n.nodeType===1 &&
        (n.matches('.editor-group-watermark') || n.querySelector('.editor-group-watermark')))) {
        decorate();
        return;
      }
    }
  }).observe(editor,{childList:true,subtree:true});
}
