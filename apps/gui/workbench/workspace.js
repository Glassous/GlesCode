function configure(options) {
  const baked = __GLES_PRODUCT_JSON__;
  options.productConfiguration = {
    ...options.productConfiguration, ...baked,
    nameShort:'GlesCode', nameLong:'GlesCode',
    enableTelemetry:false
  };
  const palette = (paper, rail, text, accent, line, selected) => ({
    'editor.background':paper, 'editor.foreground':text, 'sideBar.background':rail,
    'activityBar.background':rail, 'activityBar.activeBorder':accent,
    'activityBar.foreground':accent, 'focusBorder':accent,
    'activityBar.inactiveForeground':text, 'activityBar.activeBackground':selected,
    'list.activeSelectionBackground':selected,'list.activeSelectionForeground':text,
    'editorGroupHeader.tabsBackground':rail, 'tab.activeBackground':paper,
    'tab.activeBorderTop':accent, 'tab.inactiveBackground':rail,
    'titleBar.activeBackground':rail, 'sideBar.border':line, 'panel.border':line,
    'sideBarSectionHeader.background':rail, 'sideBarSectionHeader.border':line,
    'sideBarTitle.foreground':text,'panelTitle.activeBorder':accent,
    'list.hoverBackground':selected,'list.inactiveSelectionBackground':selected,
    'titleBar.inactiveBackground':rail,'titleBar.activeForeground':text,
    'titleBar.inactiveForeground':text,'titleBar.border':line,
    'banner.background':selected,'banner.foreground':text,'banner.iconForeground':accent,
    'button.background':accent, 'button.foreground':paper,
    'button.hoverBackground':accent+'d8','badge.background':accent,'badge.foreground':paper,
    'statusBar.border':line, 'statusBar.noFolderBackground':rail,
    'statusBar.background':rail, 'statusBar.foreground':text,
    'terminal.background':paper, 'panel.background':paper
  });
  options.configurationDefaults = {
    ...options.configurationDefaults,
    'workbench.startupEditor':'none', 'workbench.secondarySideBar.defaultVisibility':'hidden',
    'workbench.activityBar.location':'default', 'workbench.layoutControl.enabled':false,
    'window.titleBarStyle':'custom', 'window.controlsStyle':'hidden',
    'window.autoDetectColorScheme':true, 'workbench.preferredDarkColorTheme':'Dark Modern',
    'workbench.preferredLightColorTheme':'Light Modern', 'workbench.colorCustomizations':{
      '[Dark Modern]':palette('#15181E','#1D2129','#DFE6ED','#71DFCD','#303743','#27343A'),
      '[Light Modern]':palette('#FAF9F6','#F0EFEA','#233043','#1758A8','#DDDCD8','#DDE8F7')
    },
    'window.commandCenter':true, 'workbench.tree.indent':14,
    'workbench.tree.renderIndentGuides':'onHover', 'terminal.integrated.fontSize':14,
    'editor.minimap.enabled':false,'editor.fontSize':15,'editor.lineHeight':24,
    'editor.fontFamily':"Consolas, 'Microsoft YaHei UI', monospace",
    'extensions.ignoreRecommendations':false,'extensions.autoCheckUpdates':true,
    'extensions.autoUpdate':false,'chat.disableAIFeatures':true,
    'security.workspace.trust.enabled':true,
    'security.workspace.trust.startupPrompt':'always',
    'security.workspace.trust.banner':'untilDismissed',
    'security.workspace.trust.untrustedFiles':'prompt',
    'telemetry.telemetryLevel':'off','update.mode':'none','diffEditor.renderSideBySide':true,
    'remote.extensionKind':__GLES_REMOTE_KIND_MAP__
  };
}
