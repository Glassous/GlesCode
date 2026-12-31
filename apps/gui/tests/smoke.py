"""End-to-end check using Edge, a disposable Git repo and the actual packaged server."""
import pathlib
import re
import secrets
import subprocess as sp
import tempfile
from playwright.sync_api import sync_playwright

repo = pathlib.Path(__file__).resolve().parents[3]
root = repo / 'dist/runtime'
scratch = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
project = pathlib.Path(scratch.name) / 'demo'
project.mkdir()
source = project / 'main.ts'

def git(*args):
    return sp.check_output(['git', *args], cwd=project, text=True).strip()

git('init', '-q')
git('config','user.name','GlesCode Test')
git('config','user.email','test@example.invalid')
git('config','commit.gpgsign','false')
source.write_text('const app = 1\n')
git('add','main.ts')
git('commit','-qm','init')
token = secrets.token_hex()
p = sp.Popen([root/'node.exe','out/server-main.js','--host','127.0.0.1','--port','0',
              '--connection-token',token,'--server-data-dir',project.parent/'data',
              '--telemetry-level','off'], cwd=root, stdout=sp.PIPE, text=True)
try:
    for line in p.stdout:
        match = re.search(r'listening on (\d+)',line)
        if match:
            break
    else:
        raise RuntimeError('Server did not start')
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel='msedge')
        page = browser.new_page()
        page.set_default_timeout(18000)
        page.on('pageerror',lambda e:print(str(e)[:200]))
        page.on('response',lambda r:print(r.status,r.url.split('?')[0][:145]) if r.status>=400 else None)
        page.goto(f'http://127.0.0.1:{match[1]}/?tkn={token}&folder=/'+project.as_posix())
        row = page.locator('.monaco-list-row').filter(has_text='main.ts').first
        row.wait_for()
        page.wait_for_timeout(4000)
        home = page.locator('.gles-home')
        home.wait_for()
        assert '资源管理器' in page.locator('.sidebar').inner_text()
        assert page.evaluate('document.documentElement.lang') == 'zh-CN'
        page.screenshot(path=repo / '.cache/home.png')
        tools = page.locator('.gles-tools')
        tools.get_by_role('button',name='切换侧栏').click()
        row.wait_for(state='hidden')
        tools.get_by_role('button',name='切换侧栏').click()
        row.wait_for()
        tools.get_by_role('button',name='命令面板').click()
        page.wait_for_selector('.quick-input-widget input')
        page.keyboard.press('Escape')
        home.get_by_role('button', name='转到文件').click()
        page.wait_for_selector('.quick-input-widget input')
        page.keyboard.press('Escape')
        home.get_by_role('button', name='全局搜索').click()
        page.wait_for_selector('.search-view')
        home.get_by_role('button', name='查看更改').click()
        page.wait_for_selector('.scm-view, .scm-viewlet, .scm-input')
        page.keyboard.press('Control+Shift+e')
        row.wait_for()
        print('HOME OK')
        key = page.keyboard
        def command(name):
            key.press('Control+Shift+p')
            key.insert_text(name)
            page.wait_for_timeout(650)
            key.press('Enter')
        command('管理工作区信任')
        page.wait_for_timeout(1400)

        page.get_by_text('信任',exact=True).first.click()
        page.wait_for_selector('.workspace-trust-trusted')
        page.locator('.monaco-modal-editor-block .codicon-close').first.click()
        page.wait_for_timeout(1800)
        row.dblclick()
        page.wait_for_selector('.editor .view-line')
        page.wait_for_timeout(1200)
        key.press('Control+a')
        key.type('const app = 2')
        page.emulate_media(color_scheme='dark')
        page.wait_for_selector('.monaco-workbench.vs-dark')
        page.screenshot(path=repo / '.cache/edit-dark.png')
        page.emulate_media(color_scheme='light')
        page.wait_for_selector('.monaco-workbench.vs')
        key.press('Control+s')
        page.wait_for_timeout(1600)
        assert source.read_text().strip()=='const app = 2',source.read_text()
        print('SAVE OK')
        key.press('Control+Shift+g')
        page.wait_for_selector('.scm-view, .scm-viewlet, .scm-input')
        page.wait_for_timeout(1800)
        row.dblclick()
        page.wait_for_selector('.monaco-diff-editor')
        print('DIFF OK')
        page.locator('.gles-tools').get_by_role('button',name='切换终端').click()
        page.wait_for_selector('.xterm')
        page.wait_for_timeout(4000)
        key.type('git status --short > .git/terminal-test.txt')
        key.press('Enter')
        page.wait_for_timeout(2100)
        result = (project/'.git/terminal-test.txt').read_bytes().replace(b'\x00',b'')
        assert b'M main.ts' in result
        print('PTY OK')
        page.screenshot(path=repo / '.cache/flow.png')
        command('Git: 暂存所有更改')
        page.wait_for_timeout(1700)
        assert git('diff','--cached','--name-only')=='main.ts'
        print('STAGE OK')
        page.locator('.scm-input .monaco-editor').first.click()
        key.type('preview test')
        key.press('Control+Enter')
        page.wait_for_timeout(3200)
        assert git('log','-1','--format=%s')=='preview test'
        print('COMMIT OK')
        browser.close()
finally:
    sp.run(['taskkill','/pid',str(p.pid),'/T','/F'],stdout=sp.DEVNULL)
    scratch.cleanup()
