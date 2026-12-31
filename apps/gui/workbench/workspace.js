function configure(options) {
  options.productConfiguration = {
    ...options.productConfiguration, nameShort:'GlesCode', nameLong:'GlesCode',
    extensionsGallery:undefined,  enableTelemetry:false
  };
  const palette = (paper, rail, text, accent, line, selected) => ({
    'editor.background':paper, 'editor.foreground':text, 'sideBar.background':rail,
    'activityBar.background':rail, 'activityBar.activeBorder':accent,
    'activityBar.foreground':accent, 'focusBorder':accent,
    'list.activeSelectionBackground':selected,'list.activeSelectionForeground':text,
    'editorGroupHeader.tabsBackground':rail, 'tab.activeBackground':paper,
    'tab.activeBorderTop':accent, 'tab.inactiveBackground':rail,
    'titleBar.activeBackground':rail, 'sideBar.border':line, 'panel.border':line,
    'statusBar.background':rail, 'statusBar.foreground':text,
    'terminal.background':paper, 'panel.background':paper
  });
  options.configurationDefaults = {
    ...options.configurationDefaults,
    'workbench.startupEditor':'none', 'workbench.secondarySideBar.defaultVisibility':'hidden',
    'workbench.activityBar.location':'top', 'workbench.layoutControl.enabled':false,
    'window.autoDetectColorScheme':true, 'workbench.preferredDarkColorTheme':'Dark Modern',
    'workbench.preferredLightColorTheme':'Light Modern', 'workbench.colorCustomizations':{
      '[Dark Modern]':palette('#15181E','#1D2129','#DFE6ED','#71DFCD','#303743','#27343A'),
      '[Light Modern]':palette('#FAF9F6','#F0EFEA','#233043','#1758A8','#DDDCD8','#DDE8F7')
    },
    'editor.minimap.enabled':false,'editor.fontSize':15,'editor.lineHeight':24,
    'editor.fontFamily':"Consolas, 'Microsoft YaHei UI', monospace",
    'extensions.ignoreRecommendations':true,'extensions.autoCheckUpdates':false,
    'extensions.autoUpdate':false,'chat.disableAIFeatures':true,
    'telemetry.telemetryLevel':'off','update.mode':'none','diffEditor.renderSideBySide':true
  };
}
