import fs from 'node:fs';

// Translation keys are stable across more releases than the positional message IDs.
const load = name => JSON.parse(fs.readFileSync(new URL('./zh-cn/'+name+'.json', import.meta.url)));
const extensions = load('extensions');

export function localize(root, read, write) {
  const dictionary = load('workbench');
  dictionary['vs/workbench/contrib/preferences/browser/keyboardLayoutPicker'].keyboardLayout = '键盘布局: {0}';
  const keys = JSON.parse(read('out/nls.keys.json'));
  const original = JSON.parse(read('out/nls.messages.json'));
  const localized = [];
  let translated = 0;
  for (const [module, ids] of keys) {
    for (const id of ids) {
      const english = original[localized.length];
      const value = dictionary[module]?.[id];
      // Avoid dropping dynamic values when an upstream message changes.
      const slots = text => [...new Set(text.match(/\{\d+\}/g) ?? [])].sort().join();
      if (typeof value === 'string' && slots(value) === slots(english)) {
        localized.push(value);
        translated++;
      } else {
        localized.push(english);
      }
    }
  }
  if (localized.length !== original.length || translated < original.length * 0.95)
    throw Error('工作台语言资源与运行时不兼容');
  console.log('中文工作台消息匹配', translated, '/', original.length);
  const script = read('out/nls.messages.js').split('globalThis._VSCODE_NLS_MESSAGES=')[0];
  write('out/nls.messages.js', script+'globalThis._VSCODE_NLS_LANGUAGE="zh-cn";\nglobalThis._VSCODE_NLS_MESSAGES='+JSON.stringify(localized)+';');
  write('out/nls.messages.json',JSON.stringify(localized));

  const bundles = {};
  for (const [id, data] of Object.entries(extensions)) {
    const path = 'extensions/'+id.replace(/^vscode\./,'')+'/package.nls.json';
    if (!fs.existsSync(root+path)) continue;
    const manifest = JSON.parse(read(path));
    for (const key of Object.keys(manifest)) {
      if (typeof data.package?.[key] === 'string') manifest[key] = data.package[key];
    }
    write(path,JSON.stringify(manifest));
    if (data.bundle) bundles[id] = data.bundle;
  }
  const host = 'out/vs/workbench/api/node/extensionHostProcess.js';
  const hook = 'async initializeLocalizedMessages(t){';
  const code = read(host);
  if (code.includes('const glesBundles=')) throw Error('内置组件宿主已注入中文资源，请先重新解压运行时');
  if (code.split(hook).length !== 2) throw Error('无法定位内置组件翻译入口');
  const inject = 'if(t.isBuiltin){const messages=glesBundles[t.identifier.value.toLowerCase()];if(messages)this.bundleCache.set(t.identifier.value,{contents:messages});return}';
  write(host, 'const glesBundles='+JSON.stringify(bundles)+';\n'+code.replace(hook,hook+inject));
}

export function localizeWeb(code) {
  const packages = Object.fromEntries(Object.entries(extensions).map(([id,data])=>[id.toLowerCase(),data.package]));
  const hook = 'async localizeManifest(o,e,t){';
  if (!code.includes(hook)) throw Error('无法定位浏览器组件翻译入口');
  return code.replace(hook,()=>hook+'t={...t,...('+JSON.stringify(packages)+')[String(o).toLowerCase()]};');
}
