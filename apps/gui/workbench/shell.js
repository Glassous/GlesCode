function mount(commands) {
  const run = id => commands.executeCommand(id).catch(error => console.error(error));
  const actions = [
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
    el.onclick = () => run(command);
    return el;
  }
  const container = document.querySelector('.monaco-workbench');
  if (!container) return;
  const tools = document.createElement('div');
  tools.className = 'gles-tools';
  tools.append(button(['workbench.action.toggleSidebarVisibility','layout-sidebar-left','切换侧栏','Ctrl+B']),
               button(actions[3]), button(['workbench.action.showCommands','keyboard','命令面板','Ctrl+Shift+P']));
  const title = container.querySelector('.part.titlebar .titlebar-right');
  title?.prepend(tools);
  document.documentElement.lang = 'zh-CN';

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
      home.append(name, ...actions.map(button));
      area.append(home);
    }
  }
  decorate();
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
