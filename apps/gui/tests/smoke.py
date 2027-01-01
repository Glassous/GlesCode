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
        # 1. 验证无文件夹（欢迎）模式
        page.goto(f'http://127.0.0.1:{match[1]}/?tkn={token}')
        welcome_home = page.locator('.gles-home')
        welcome_home.wait_for()
        page.wait_for_timeout(1500)
        for label in ['打开文件夹','新建文件','打开文件','切换终端']:
            assert welcome_home.get_by_role('button', name=label, exact=True).is_visible(), f'welcome action missing: {label}'
        assert page.locator('.part.banner').first.is_hidden(), 'empty window should not show restricted banner'
        tb_welcome = page.locator('.monaco-workbench .part.titlebar').first
        tb_welcome_box = tb_welcome.bounding_box()
        assert tb_welcome_box and abs(tb_welcome_box['y']) < 1, f'welcome titlebar should stay at y=0, got {tb_welcome_box}'
        page.screenshot(path=repo / '.cache/welcome.png')
        print('WELCOME OK')

        # 2. 打开未信任文件夹，验证信任弹窗与横幅位置
        page.goto(f'http://127.0.0.1:{match[1]}/?tkn={token}&folder=/'+project.as_posix())
        dialog = page.locator('.monaco-dialog-box')
        dialog.wait_for(state='visible', timeout=18000)
        assert '是否信任此文件夹中的文件的作者' in dialog.inner_text(), f'unexpected trust dialog: {dialog.inner_text()[:200]}'
        page.screenshot(path=repo / '.cache/trust-dialog.png')
        dialog.get_by_role('button', name=re.compile('我不信任')).click()
        dialog.wait_for(state='hidden')
        print('TRUST DIALOG OK')
        row = page.locator('.monaco-list-row').filter(has_text='main.ts').first
        row.wait_for()
        page.wait_for_timeout(4000)
        home = page.locator('.gles-home')
        home.wait_for()
        assert '资源管理器' in page.locator('.sidebar').inner_text()
        assert page.evaluate('document.documentElement.lang') == 'zh-CN'

        # 左侧固定竖向活动栏与精简入口（资源管理器 / 搜索 / Git / 扩展）。
        activity = page.locator('.monaco-workbench .part.activitybar')
        activity.wait_for(state='visible')
        box = activity.bounding_box()
        assert box and box['x'] < 5 and box['width'] < 65, f'unexpected activitybar box: {box}'
        for icon in ['codicon-explorer-view-icon','codicon-search-view-icon','codicon-source-control-view-icon','codicon-extensions-view-icon']:
            assert activity.locator('.' + icon).first.is_visible(), f'missing activity icon {icon}'
        tb = page.locator('.monaco-workbench .part.titlebar').first
        tb.wait_for(state='visible')
        drag = page.evaluate("() => getComputedStyle(document.querySelector('.monaco-workbench .part.titlebar')).getPropertyValue('--app-region').trim()")
        assert drag == 'drag', f'titlebar app-region expected drag, got {drag!r}'
        tb_box = tb.bounding_box()
        assert tb_box and abs(tb_box['y']) < 1, f'titlebar should stay at y=0 even with banner, got {tb_box}'
        bn = page.locator('.monaco-workbench .part.banner').first
        bn.wait_for(state='visible')
        bn_box = bn.bounding_box()
        assert bn_box and bn_box['y'] >= tb_box['height'] - 1, f'banner must sit below titlebar, got titlebar={tb_box}, banner={bn_box}'
        assert not page.locator('.part.sidebar .composite-bar .codicon-explorer-view-icon').first.is_visible()
        print('ACTIVITYBAR OK')
        page.screenshot(path=repo / '.cache/home.png')
        tools = page.locator('.gles-tools')
        tools.get_by_role('button',name='切换侧栏').click()
        row.wait_for(state='hidden')
        tools.get_by_role('button',name='切换侧栏').click()
        row.wait_for()
        tools.get_by_role('button',name='命令面板').click()
        page.wait_for_selector('.quick-input-widget input')
        page.keyboard.press('Escape')
        for label in ['切换侧栏','切换面板','切换终端','切换深浅主题','命令面板']:
            assert tools.get_by_role('button', name=label).is_visible(), f'titlebar tool missing: {label}'
        print('TOOLS VISIBLE OK')
        # 扩展视图可打开，搜索框与商店配置可用
        activity.locator('.codicon-extensions-view-icon').first.click()
        search_box = page.locator('.part.sidebar .extensions-search-container').first
        search_box.wait_for(state='visible', timeout=18000)
        assert search_box.locator('.suggest-input-container').count() == 1
        search_box.click()
        page.keyboard.type('markdown')
        page.wait_for_timeout(400)
        assert page.locator('.part.sidebar .suggest-input-placeholder').first.is_hidden(), 'extension search input did not accept text'
        page.keyboard.press('Control+Shift+e')
        row.wait_for()
        print('EXT VIEW OK')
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
        panel = page.locator('.part.panel').first
        panel_before = panel.is_visible()
        tools.get_by_role('button', name='切换面板').click()
        page.wait_for_timeout(1000)
        assert panel.is_visible() != panel_before, 'panel toggle did not change visibility'
        tools.get_by_role('button', name='切换面板').click()
        page.wait_for_timeout(1000)
        assert panel.is_visible() == panel_before, 'panel toggle did not restore visibility'
        print('PANEL TOGGLE OK')
        row.dblclick()
        page.wait_for_selector('.editor .view-line')
        page.wait_for_timeout(1200)
        key.press('Control+a')
        key.type('const app = 2')
        page.emulate_media(color_scheme='dark')
        page.wait_for_timeout(1500)
        page.wait_for_selector('.monaco-workbench.vs-dark')
        page.screenshot(path=repo / '.cache/edit-dark.png')
        page.emulate_media(color_scheme='light')
        page.wait_for_selector('.monaco-workbench.vs')
        key.press('Control+s')
        page.wait_for_timeout(1600)
        assert source.read_text().strip()=='const app = 2',source.read_text()
        print('SAVE OK')
        # 顶栏主题开关在自动跟随主题验证之后测试，避免干扰 emulate_media 断言。
        before_dark = page.evaluate("document.querySelector('.monaco-workbench').classList.contains('vs-dark')")
        tools.get_by_role('button', name='切换深浅主题').click()
        page.wait_for_timeout(1200)
        after_dark = page.evaluate("document.querySelector('.monaco-workbench').classList.contains('vs-dark')")
        assert before_dark != after_dark, 'theme toggle button did not switch theme'
        tools.get_by_role('button', name='切换深浅主题').click()
        page.wait_for_timeout(1200)
        print('THEME TOGGLE OK')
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

        # 3. 验证 glesopen 原生 payload 打开带空格文件并清理地址栏参数
        spaced = project / 'note with space.ts'
        spaced.write_text('export const openedViaParam = 42\n')
        from urllib.parse import quote
        page.goto(f'http://127.0.0.1:{match[1]}/?tkn={token}&folder=/{quote(project.as_posix())}&glesopen={quote(spaced.as_posix())}')
        page.locator('.tabs-container .tab', has_text='note with space.ts').first.wait_for(state='visible', timeout=18000)
        page.wait_for_selector('.editor .view-line')
        assert 'openedViaParam' in page.locator('.editor .view-lines').first.inner_text()
        cur_search = page.evaluate('location.search')
        assert 'glesopen' not in cur_search and 'payload' not in cur_search, f'url params not cleaned: {cur_search}'
        print('GLESOPEN OK')
        browser.close()
finally:
    sp.run(['taskkill','/pid',str(p.pid),'/T','/F'],stdout=sp.DEVNULL)
    scratch.cleanup()
