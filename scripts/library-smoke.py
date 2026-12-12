#!/usr/bin/env python3
"""Native group/library/ZIP acceptance using isolated synthetic content."""
import contextlib
import importlib.util
import json
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import time
import zipfile

ROOT=pathlib.Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location('support_smoke',ROOT/'scripts/support-smoke.py')
smoke=importlib.util.module_from_spec(spec);spec.loader.exec_module(smoke)
DATA=pathlib.Path(os.environ['XDG_DATA_HOME']).resolve()
assert DATA.is_relative_to(ROOT/'var'), 'Use isolated app-owned test data'
CONFIG_NAME='tauri.dev.conf.json' if os.environ.get('HRUNGNIR_LIBRARY_DEV_PROFILE')=='1' else 'tauri.conf.json'
CONFIG=json.loads((ROOT/'src-tauri'/CONFIG_NAME).read_text())
APP_DATA=DATA/CONFIG['identifier']
RUN_DIR=os.environ.get('HRUNGNIR_LIBRARY_RUN_DIR')
OUTPUT=pathlib.Path(RUN_DIR) if RUN_DIR else ROOT/'var/library-smoke'
OUTPUT.mkdir(parents=True,exist_ok=True)

def click(selector):smoke.execute('document.querySelector(arguments[0]).click()',[selector])
def value(selector,value):smoke.execute('const el=document.querySelector(arguments[0]);el.value=arguments[1];el.dispatchEvent(new Event("input",{bubbles:true}));el.dispatchEvent(new Event("change",{bubbles:true}));',[selector,value])
def ready():smoke.wait(lambda:smoke.execute('return !document.querySelector("#browse-submit").disabled'))
def dialog(title):return smoke.wait(lambda:next((window for window,name in smoke.visible_window_titles() if title in name),None),20,title)
def choose(window,path):
    smoke.dialog_key(window,'ctrl+l')
    subprocess.run(['xdotool','type','--clearmodifiers',str(path)],check=True)
    subprocess.run(['xdotool','key','Return'],check=True)

def stop_after_interrupt():
    def expired(_signal, _frame):
        raise TimeoutError('Interrupted WebDriver cleanup deadline exceeded')

    previous = signal.signal(signal.SIGALRM, expired)
    try:
        signal.setitimer(signal.ITIMER_REAL, 2)
        with contextlib.suppress(Exception, KeyboardInterrupt):
            smoke.stop_app(timeout=2)
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous)


def handle_failure(filename):
    try:
        capture_failure(filename)
        with contextlib.suppress(Exception):
            smoke.stop_app()
    except KeyboardInterrupt:
        stop_after_interrupt()
        raise


def capture_failure(filename):
    with contextlib.suppress(Exception):
        print('Native library failure:',smoke.execute('return {library:document.querySelector("#library-status").textContent,group:document.querySelector("#group-status").textContent}'),flush=True)
    with contextlib.suppress(Exception):
        smoke.screenshot(OUTPUT/filename)


def read_restored_discussion(archive):
    """Import into the second driver's fresh profile, then read after restart."""
    second_url=os.environ.get('HRUNGNIR_LIBRARY_SECOND_WEBDRIVER_URL')
    second_home=os.environ.get('HRUNGNIR_LIBRARY_SECOND_XDG_DATA_HOME')
    if not second_url and not second_home:
        return False
    assert second_url and second_home, 'The cold profile requires both supervisor settings'
    second_data=pathlib.Path(second_home).resolve(strict=True)
    assert second_data.is_relative_to(ROOT/'var') and second_data!=DATA
    assert not any(second_data.iterdir()), 'Cold data root is not empty'
    source_url=smoke.WEBDRIVER
    assert second_url.rstrip('/')!=source_url, 'Cold profile requires a separate driver'
    smoke.stop_app()
    try:
        smoke.WEBDRIVER=second_url.rstrip('/')
        smoke.start_app();ready();click('#tab-library')
        assert (second_data/CONFIG['identifier']).is_dir(), 'Second driver is not using the expected dev data root'
        assert not smoke.invoke('library_state')['items'], 'The second driver is not using a fresh profile'
        click('#library-import');choose(dialog('Import Hrungnir library'),archive)
        smoke.wait(lambda:smoke.execute('return document.querySelector("#library-status").textContent === "Library bundle imported." && !!document.querySelector("[data-library-id=t3_librarytest]")'))
        before=smoke.invoke('app_diagnostics')
        assert before['logging']['session'] and smoke.proxy_requests(before)==0
        smoke.stop_app();smoke.start_app();ready();click('#tab-library')
        after=smoke.invoke('app_diagnostics')
        assert after['logging']['session'] and after['logging']['session']!=before['logging']['session']
        assert smoke.proxy_requests(after)==0
        value('#library-search','discussion needle')
        smoke.wait(lambda:smoke.execute('return document.querySelector("[data-library-id=t3_librarytest]")?.textContent.includes("Comment match")'))
        click('[data-library-id="t3_librarytest"] .button.secondary')
        smoke.wait(lambda:smoke.execute('return !document.querySelector("#reader-panel").hidden && '
                   'document.activeElement?.matches("[data-comment-id=t1_libraryreply].anchor-target") && '
                   'document.activeElement.textContent.includes("A saved nested discussion needle.")'))
        read_proxy=smoke.proxy_requests(smoke.invoke('app_diagnostics'))
        assert read_proxy==0
        smoke.screenshot(OUTPUT/'cold-restored-reader.png')
        evidence={'session_before':before['logging']['session'], 'session_after':after['logging']['session'],
                  'proxy_before':smoke.proxy_requests(before), 'proxy_after_restart':smoke.proxy_requests(after),
                  'proxy_after_read':read_proxy}
        smoke.stop_app()
    except KeyboardInterrupt:
        stop_after_interrupt()
        raise
    except Exception:
        handle_failure('cold-failure.png')
        raise
    finally:
        smoke.session=None
        smoke.WEBDRIVER=source_url
    smoke.start_app();ready();click('#tab-library')
    return evidence


def main():
    if sys.flags.optimize:
        raise SystemExit('Native acceptance requires Python assertions enabled')
    results={}
    try:
        smoke.start_app();ready()
        if CONFIG_NAME=='tauri.dev.conf.json':
            assert APP_DATA.is_dir(), 'Build the native smoke app using the dev configuration'
        template=json.loads((ROOT/'fixtures/thread.json').read_text())
        for ident,title in [('t3_librarytest','Protected library post'),('t3_expiringtest','Old unsaved post')]:
            thread=dict(template,id=ident,title=title,subreddit='soccer',captured_at=int(time.time())-7200,
                        comments=[{'id':'t1_libraryparent','parent_id':ident,'body':'Fixture parent.'},
                                  {'id':'t1_libraryreply','parent_id':'t1_libraryparent','body':'A saved nested discussion needle.'}],missing=[],source='proxy',comments_status='partial_proxy',link_url='https://v.redd.it/clip123')
            smoke.invoke('import_json',{'json':json.dumps(thread)})
        directory=APP_DATA/'media/t3_librarytest';directory.mkdir(parents=True,exist_ok=True)
        shutil.copy2(ROOT/'var/compact-fixture.mp4',directory/'media.mp4')
        (directory/'complete.json').write_text(json.dumps({'sources':['https://v.redd.it/clip123/HLSPlaylist.m3u8'],'files':['media.mp4']}))
        smoke.stop_app();smoke.start_app();ready()
        click('[data-thread-id="t3_librarytest"] .thread-open')
        smoke.wait(lambda:smoke.execute('return !!document.querySelector("#save-post-collection")'))
        assert smoke.execute('return document.querySelector("#save-post-forever").checked')
        value('#save-post-collection','Matches')
        click('.reader-save-panel .button.primary')
        smoke.wait(lambda:smoke.execute('return document.querySelector("#save-post-status").textContent.startsWith("Saved")'))
        click('#settings-open')
        existing=smoke.invoke('library_state')['groups']
        if existing:value('#group-select',existing[0]['id'])
        value('#group-name','Football')
        value('#group-subreddits','soccer, denmark')
        value('#group-post-hours','1')
        value('#group-media-hours','48')
        click('#group-save')
        smoke.wait(lambda:len(smoke.invoke('library_state')['groups'])==1)
        state=smoke.invoke('library_state')
        assert state['groups'][0]['post_cache_hours']==1 and state['groups'][0]['watched_media_hours']==48
        snapshot=smoke.invoke('snapshot')
        assert [thread['id'] for thread in snapshot['threads']]==['t3_librarytest']
        assert (directory/'media.mp4').is_file()
        smoke.wait(lambda:smoke.execute('return !document.querySelector("[data-thread-id=t3_expiringtest]")'))
        click('#settings-close');click('#tab-library')
        smoke.wait(lambda:smoke.execute('return !!document.querySelector("[data-library-id=t3_librarytest]")'))
        assert smoke.execute('return document.querySelector("[data-library-id=t3_librarytest]").textContent.includes("keep forever")')
        value('#library-search','discussion needle')
        smoke.wait(lambda:smoke.execute('return document.querySelector("[data-library-id=t3_librarytest]")?.textContent.includes("Comment match")'))
        click('[data-library-id="t3_librarytest"] .button.secondary')
        smoke.wait(lambda:smoke.execute('return document.querySelector("#thread-view").textContent.includes("saved nested discussion")'))
        assert smoke.execute('return !!document.querySelector("[data-comment-id=t1_libraryreply].anchor-target")')
        assert smoke.proxy_requests(smoke.invoke('app_diagnostics'))==0
        results['save_group_ttl_protection_and_offline_open']=True
        click('#tab-library')
        archive=OUTPUT/f'library-{int(time.time()*1000)}.zip'
        click('#library-export');choose(dialog('Export saved library'),archive.with_suffix(''))
        smoke.wait(archive.is_file,20,'native saved-library export')
        with zipfile.ZipFile(archive) as bundle:
            assert bundle.testzip() is None
            assert bundle.read('media/t3_librarytest/media.mp4')==(directory/'media.mp4').read_bytes()
            manifest=json.loads(bundle.read('manifest.json'))
            assert manifest['items'][0]['keep_forever']
        results['native_zip_export_with_media_bytes']=True
        restored=OUTPUT/f'restored-{int(time.time()*1000)}'
        executable=ROOT/'src-tauri/target/debug/offline-reader-desktop'
        subprocess.run([str(executable),'--cli','--data-dir',str(restored),'library','import',str(archive)],env={key:value for key,value in os.environ.items() if key!='DISPLAY'},check=True,capture_output=True,text=True)
        listing=subprocess.run([str(executable),'--cli','--data-dir',str(restored),'library','list'],check=True,capture_output=True,text=True)
        imported=json.loads(listing.stdout)
        assert imported['items'][0]['thread']['title']=='Protected library post'
        assert imported['groups'][0]['name']=='Football'
        assert (restored/'media/t3_librarytest/media.mp4').read_bytes()==(directory/'media.mp4').read_bytes()
        results['headless_packaged_cli_restore']=True
        cold=read_restored_discussion(archive)
        if cold:
            results['second_profile_native_restore_reader_discussion']=True
            results['cold_restore_diagnostics']=cold
        # Native import reuses identical media and preserves the existing protection.
        click('#library-import');window=dialog('Import Hrungnir library');choose(window,archive)
        time.sleep(.3)
        if any(candidate==window for candidate,_ in smoke.visible_window_titles()):smoke.dialog_key(window,'Return')
        smoke.wait(lambda:smoke.execute('return document.querySelector("#library-status").textContent.includes("Library bundle imported")'))
        assert smoke.invoke('library_state')['items'][0]['keep_forever']
        results['native_zip_import']=True
        smoke.invoke('prune_cache',{'before':253402300800})
        assert smoke.invoke('snapshot')['threads'][0]['id']=='t3_librarytest'
        smoke.stop_app();smoke.start_app();ready();click('#tab-library')
        smoke.wait(lambda:smoke.execute('return !!document.querySelector("[data-library-id=t3_librarytest]")'))
        assert smoke.invoke('library_state')['groups'][0]['name']=='Football'
        assert (directory/'media.mp4').is_file()
        results['protection_groups_and_library_survive_restart']=True
        linked_bundle=os.environ.get('HRUNGNIR_LINKED_BUNDLE')
        if linked_bundle:
            value('#library-search','')
            click('#library-import');window=dialog('Import Hrungnir library');choose(window,pathlib.Path(linked_bundle))
            time.sleep(.3)
            if any(candidate==window for candidate,_ in smoke.visible_window_titles()):smoke.dialog_key(window,'Return')
            smoke.wait(lambda:smoke.execute('return document.querySelector("#library-status").textContent.includes("Library bundle imported")'))
            linked={}
            for kind in ['article','image','video']:
                value('#library-kind-filter',kind)
                smoke.wait(lambda:smoke.execute('return !!document.querySelector("#library-items .button.secondary")'))
                click('#library-items .button.secondary')
                smoke.wait(lambda:smoke.execute('return document.querySelector("#library-status").textContent.includes("Opened saved content")'))
                if kind=='article':
                    assert len(smoke.execute('return document.querySelector("#library-detail .thread-body").textContent'))>80
                elif kind=='image':
                    smoke.wait(lambda:smoke.execute('return document.querySelector("#library-detail img")?.naturalWidth > 0'))
                else:
                    assert smoke.execute('const v=document.querySelector("#library-detail video"); return !!v && v.src.startsWith("http://127.0.0.1:") && v.controls && !v.autoplay')
                linked[kind]=True
            results['restored_article_image_and_video_open_offline']=linked
            value('#library-kind-filter','')
        assert smoke.proxy_requests(smoke.invoke('app_diagnostics'))==0
        smoke.screenshot(OUTPUT/'library.png')
        results.update(platform='Linux Tauri/WebKitGTK; native Mac pending')
        if RUN_DIR:
            assert results.get('second_profile_native_restore_reader_discussion')
            (OUTPUT/'provisional.json').write_text(json.dumps(results,indent=2))
        else:
            results['status']='passed'
            (OUTPUT/'result.json').write_text(json.dumps(results,indent=2));print(json.dumps(results),flush=True)
        smoke.stop_app()
    except KeyboardInterrupt:
        stop_after_interrupt()
        raise
    except Exception:
        handle_failure('failure.png')
        raise

if __name__=='__main__':main()
