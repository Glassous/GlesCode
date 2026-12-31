import { localize, localizeWeb } from './localize.mjs';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('../../../dist/runtime/', import.meta.url));
const ui = 'out/vs/code/browser/workbench/workbench';
const read = f => fs.readFileSync(root+f,'utf8');
const write = (f,s) => fs.writeFileSync(root+f,s);
localize(root, read, write);
write(ui+'.html', read(ui+'.html')
  .replace('<html>', '<html lang="zh-CN">')
  .replace(/<script type="module" src="{{WORKBENCH_NLS_URL}}"><\/script>/, '')
  .replace('The editor failed to load','编辑器加载失败')
  .replace(/<p>A proxy,.*?<\/p>/,'<p>请检查本地服务与网络代理，然后重新打开 GlesCode。</p>'));
const product = JSON.parse(read('product.json'));
delete product.extensionsGallery;

Object.assign(product,{nameShort:'GlesCode',nameLong:'GlesCode',applicationName:'glescode',dataFolderName:'.glescode',serverDataFolderName:'.glescode-server',enableTelemetry:false});
write('product.json',JSON.stringify(product,null,2));

// These adapters are pinned to the archive digest in build.ps1. Stop on upstream drift.
for(const file of ['out/server-main.js',ui+'.js']){
 let code=read(file);
 if(code.includes('/* GlesCode policy */')) throw Error('Re-extract runtime before patching');
 const patch=(pattern,insert)=>{
  let n=0;
  code=code.replace(pattern,m=>{n++;return m+insert});
  if(!n)throw Error('Missing hook '+pattern+' in '+file);
 };
 patch(/async scanUserExtensions\([^)]*\)\{/g,'return [];');
 patch(/async scanExtensionsUnderDevelopment\([^)]*\)\{/g,'return [];');
 patch(/async (?:installVSIX|installFromGallery|installGalleryExtensions|installFromLocation|installExtensions)\([^)]*\)\{/g,'throw new Error("GlesCode only supports built-in extensions");');
 patch(/async install\([^)]*\)\{(?=this.logService.trace\("ExtensionManagementService#install)/g,'throw new Error("VSIX disabled");');
 code=code.replaceAll('extensionsGallery:{serviceUrl:', 'unusedGallery:{serviceUrl:');
 if(file===ui+'.js'){
  code=localizeWeb(code);
  const mounted = 'e=t,mq.complete(t)';
  if(code.split(mounted).length!==2) throw Error('无法定位工作台启动入口');
  const mount=fs.readFileSync(new URL('./shell.js',import.meta.url),'utf8');
  code=code.replace(mounted,()=>mounted+';('+mount+')(t.commands)');
  // REH ships executable built-ins for the Node host, not browser workers.
  patch(/this\.builtinExtensionsPromises=c\./g,'filter(x=>!x.packageJSON.main&&!x.packageJSON.browser).');
  const key='let e=JSON.parse(o),t=NTs("vscode-secret-key-path")';
  if(!code.includes(key)) throw Error('Workbench entry changed');
  code=code.replace(key,()=> 'let e=JSON.parse(o);('+fs.readFileSync(new URL('./workspace.js',import.meta.url),'utf8')+')(e);let t=NTs("vscode-secret-key-path")');
 }
 if (file==='out/server-main.js') {
   code='if(process.argv.slice(2).some(x=>/^--(?:install-extension|install-builtin-extension|update-extensions|extensionDevelopmentPath)(?:=|$)/i.test(x))){console.error("Extension installation disabled");process.exit(1)}\n'+code;
 }
 write(file,'/* GlesCode policy */\n'+code);
}
write(ui+'.css', read(ui+'.css')+'\n'+fs.readFileSync(new URL('./workspace.css',import.meta.url),'utf8'));
