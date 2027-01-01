import { localize, localizeWeb } from './localize.mjs';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('../../../dist/runtime/', import.meta.url));
const ui = 'out/vs/code/browser/workbench/workbench';
const read = f => fs.readFileSync(root+f,'utf8');
const write = (f,s) => fs.writeFileSync(root+f,s);

const buildPalette = (paper, rail, text, accent, line, selected) => ({
  'editor.background':paper, 'editor.foreground':text, 'sideBar.background':rail,
  'activityBar.background':rail, 'activityBar.border':line, 'activityBar.activeBorder':accent,
  'activityBar.foreground':accent, 'focusBorder':accent,
  'activityBar.inactiveForeground':text, 'activityBar.activeBackground':selected,
  'activityBarBadge.background':accent, 'activityBarBadge.foreground':paper,
  'list.activeSelectionBackground':selected,'list.activeSelectionForeground':text,
  'editorGroupHeader.tabsBackground':rail, 'editorGroupHeader.tabsBorder':line,
  'tab.activeBackground':paper, 'tab.activeBorderTop':accent, 'tab.inactiveBackground':rail, 'tab.border':line,
  'titleBar.activeBackground':rail, 'sideBar.border':line, 'panel.border':line,
  'sideBarSectionHeader.background':rail, 'sideBarSectionHeader.border':line,
  'sideBarTitle.foreground':text,'panelTitle.activeBorder':accent,
  'list.hoverBackground':selected,'list.inactiveSelectionBackground':selected,
  'titleBar.inactiveBackground':rail,'titleBar.activeForeground':text,
  'titleBar.inactiveForeground':text,'titleBar.border':line,
  'banner.background':selected,'banner.foreground':text,'banner.iconForeground':accent,
  'button.background':accent, 'button.foreground':paper,
  'button.hoverBackground':accent+'d8','badge.background':accent,'badge.foreground':paper,
  'progressBar.background':accent, 'terminal.tab.activeBorder':accent,
  'menu.selectionBackground':accent, 'menu.selectionForeground':paper,
  'textLink.foreground':accent, 'textLink.activeForeground':accent,
  'statusBar.border':line, 'statusBar.noFolderBackground':rail,
  'statusBar.background':rail, 'statusBar.foreground':text,
  'statusBar.focusBorder':accent, 'statusBarItem.focusBorder':accent,
  'statusBarItem.remoteBackground':accent, 'statusBarItem.remoteForeground':paper,
  'terminal.background':paper, 'panel.background':paper
});
const darkPalette = buildPalette('#15181E','#1D2129','#DFE6ED','#71DFCD','#303743','#27343A');
const lightPalette = buildPalette('#FAF9F6','#F0EFEA','#233043','#1758A8','#DDDCD8','#DDE8F7');
const colorCustomizations = { '[Dark Modern]': darkPalette, '[Light Modern]': lightPalette };

function patchInlineColorMap(code, prefix, overrides) {
  const parts = code.split(prefix);
  if (parts.length !== 2) throw Error('无法定位工作台内置默认色表: ' + prefix);
  const start = code.indexOf('{', code.indexOf(prefix));
  let depth = 0, end = start;
  for (; end < code.length; end++) {
    const ch = code[end];
    if (ch === '{') depth++;
    else if (ch === '}') { depth--; if (depth === 0) break; }
  }
  if (depth !== 0) throw Error('无法解析工作台内置默认色表边界: ' + prefix);
  const jsonText = code.slice(start, end + 1).replace(/([{,])([A-Za-z_$][A-Za-z0-9_$]*):/g, '$1"$2":');
  const merged = Object.assign(JSON.parse(jsonText), overrides);
  return code.slice(0, start) + JSON.stringify(merged) + code.slice(end + 1);
}

localize(root, read, write);
const startupThemeStyle = `<style id="gles-boot-theme">
html,body{background:#FAF9F6;color:#233043}
@media (prefers-color-scheme:dark){html,body{background:#15181E;color:#DFE6ED}}
</style>`;
write(ui+'.html', read(ui+'.html')
  .replace('<html>', '<html lang="zh-CN">')
  .replace('<meta charset="utf-8" />', '<meta charset="utf-8" />\n\t\t' + startupThemeStyle)
  .replace(/<script type="module" src="{{WORKBENCH_NLS_URL}}"><\/script>/, '')
  .replace('background-color: #f8f8f8;', 'background-color: #FAF9F6;')
  .replace('color: #3b3b3b;', 'color: #233043;')
  .replace('background-color: #1f1f1f;', 'background-color: #15181E;')
  .replace('color: #cccccc;', 'color: #DFE6ED;')
  .replace('The editor failed to load','编辑器加载失败')
  .replace(/<p>A proxy,.*?<\/p>/,'<p>请检查本地服务与网络代理，然后重新打开 GlesCode。</p>'));

// 将 GlesCode 配色直接合并入默认现代深/浅主题 JSON，确保加载前后完全一致且不影响第三方主题。
for (const [themePath, palette] of [
  ['extensions/theme-defaults/themes/dark_modern.json', darkPalette],
  ['extensions/theme-defaults/themes/light_modern.json', lightPalette]
]) {
  const themeJson = JSON.parse(read(themePath));
  themeJson.colors = { ...themeJson.colors, ...palette };
  write(themePath, JSON.stringify(themeJson));
}

const product = JSON.parse(read('product.json'));
if (!product.extensionsGallery?.serviceUrl) throw Error('上游 product.json 缺少 Open VSX extensionsGallery 配置');

Object.assign(product,{
  nameShort:'GlesCode',nameLong:'GlesCode',applicationName:'glescode',
  dataFolderName:'.glescode',serverDataFolderName:'.glescode-server',enableTelemetry:false,
  win32DirName:'GlesCode',win32NameVersion:'GlesCode',
  win32ShellNameShort:'GlesCode',win32RegValueName:'GlesCode',
  win32AppUserModelId:'GlesCode.GlesCode',win32MutexName:'glescode',
  urlProtocol:'glescode',
  win32x64UserAppId:'{7F3B2C18-6E4A-4D9B-9A21-5C8D1E0B3A44}'
});
write('product.json',JSON.stringify(product,null,2));

// These adapters are pinned to the archive digest in build.ps1. Stop on upstream drift.
for(const file of ['out/server-main.js',ui+'.js']){
 let code=read(file);
 if(code.includes('/* GlesCode policy */')) throw Error('Re-extract runtime before patching');
 if(file===ui+'.js'){
  code=localizeWeb(code);
  // 替换 workbench.js 内嵌的首帧默认深/浅色表，彻底消除加载主题扩展前先闪 Code OSS 原生色的问题。
  code=patchInlineColorMap(code, 'var m9o={"actionBar.toggledBackground":"#383a49",', darkPalette);
  code=patchInlineColorMap(code, ',g9o={"actionBar.toggledBackground":"#dddddd",', lightPalette);
  const mounted = 'e=t,mq.complete(t)';
  if(code.split(mounted).length!==2) throw Error('无法定位工作台启动入口');
  const mount=fs.readFileSync(new URL('./shell.js',import.meta.url),'utf8');
  code=code.replace(mounted,()=>mounted+';('+mount+')(t.commands)');
  // REH ships executable built-ins for the Node host, not browser workers.
  code=code.replace(/this\.builtinExtensionsPromises=c\./g,m=>m+'filter(x=>!x.packageJSON.main&&!x.packageJSON.browser).');
  const key='let e=JSON.parse(o),t=NTs("vscode-secret-key-path")';
  if(!code.includes(key)) throw Error('Workbench entry changed');
  const remoteKindMap={};
  const pureUiContribs=new Set(['themes','iconThemes','productIconThemes','colors','keybindings','jsonValidation','jsonValidationRegistry','localizations','grammars','languages']);
  for(const dir of fs.readdirSync(root+'extensions')){
    const pj='extensions/'+dir+'/package.json';
    if(!fs.existsSync(root+pj)) continue;
    const m=JSON.parse(read(pj));
    if(m.main||m.browser) continue;
    const keys=Object.keys(m.contributes||{});
    if(keys.length&&keys.every(k=>pureUiContribs.has(k))) remoteKindMap[`${m.publisher}.${m.name}`]=['ui','web'];
  }
  if(!remoteKindMap['vscode.theme-defaults']) throw Error('未识别到内置主题扩展 theme-defaults');
  const workspaceCode=fs.readFileSync(new URL('./workspace.js',import.meta.url),'utf8')
    .replace('__GLES_PRODUCT_JSON__',()=>JSON.stringify(product))
    .replace('__GLES_COLOR_CUSTOMIZATIONS__',()=>JSON.stringify(colorCustomizations))
    .replace('__GLES_REMOTE_KIND_MAP__',()=>JSON.stringify(remoteKindMap));
  code=code.replace(key,()=> 'let e=JSON.parse(o);('+workspaceCode+')(e);let t=NTs("vscode-secret-key-path")');
 } else {
  // 中文界面已由 localize.mjs 在构建期内置。启用扩展商店后，上游会在扫描扩展前联网自动安装
  // 语言包；网络不可达时该安装永久挂起，导致扩展注册与内置主题全部卡住。
  const langMatch=code.match(/_ensureLanguagePackIsInstalled\(([a-zA-Z$]+),([a-zA-Z$]+)\)\{if\(!\(\1===([a-zA-Z$]+)\|\|!this\._extensionGalleryService\.isEnabled\(\)\)\)\{/);
  if(!langMatch || code.split(langMatch[0]).length!==2) throw Error('无法定位服务端语言包自动安装入口');
  code=code.replace(langMatch[0], langMatch[0].replace('{if(', '{if(false&&'));
 }
 write(file,'/* GlesCode policy */\n'+code);
}
write(ui+'.css', read(ui+'.css')+'\n'+fs.readFileSync(new URL('./workspace.css',import.meta.url),'utf8'));
