function configure(options) {
  const baked = __GLES_PRODUCT_JSON__;
  options.productConfiguration = {
    ...options.productConfiguration, ...baked,
    nameShort:'GlesCode', nameLong:'GlesCode',
    enableTelemetry:false
  };
  options.configurationDefaults = {
    ...options.configurationDefaults,
    'workbench.startupEditor':'none', 'workbench.secondarySideBar.defaultVisibility':'hidden',
    'workbench.activityBar.location':'default', 'workbench.layoutControl.enabled':false,
    'window.titleBarStyle':'custom', 'window.controlsStyle':'hidden',
    'window.autoDetectColorScheme':true, 'workbench.preferredDarkColorTheme':'Dark Modern',
    'workbench.preferredLightColorTheme':'Light Modern', 'workbench.colorCustomizations':__GLES_COLOR_CUSTOMIZATIONS__,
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
  // 将 glesopen 转为 Code OSS 原生 payload openFile，避免依赖脆弱的 quickOpen 定时回车。
  try {
    const currentUrl = new URL(location.href);
    const openParam = currentUrl.searchParams.get('glesopen');
    if (openParam && options.remoteAuthority) {
      const normalized = openParam.replace(/\\/g, '/').replace(/^\/+/, '');
      const encodedPath = '/' + normalized.split('/').map((seg, idx) =>
        idx === 0 && /^[A-Za-z]:$/.test(seg) ? seg : encodeURIComponent(seg)
      ).join('/');
      const fileUri = `vscode-remote://${options.remoteAuthority}${encodedPath}`;
      currentUrl.searchParams.delete('glesopen');
      currentUrl.searchParams.set('payload', JSON.stringify([['openFile', fileUri]]));
      history.replaceState(null, '', currentUrl.toString());
    }
  } catch (err) {
    console.error(err);
  }
}
