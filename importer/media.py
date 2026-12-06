"""CRC, decode, transcode and retain immutable source files for all referenced media."""
import concurrent.futures
from contextlib import ExitStack
import json
import os
import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path
from .catalog import database, members, sha, js, write_report


def command(args, binary=False):
    p = subprocess.run(args, capture_output=True, timeout=360)
    if p.returncode:
        raise ValueError(f'{Path(str(args[0])).name}: '+p.stderr.decode(errors='replace')[-1200:])
    return p.stdout if binary else p.stdout.decode()


def info(path, packets=False):
    args = ['ffprobe','-v','error','-select_streams','v:0','-show_entries',
        'stream=codec_name,width,height,sample_aspect_ratio,display_aspect_ratio']
    if packets:
        args += ['-show_packets','-show_entries','packet=pts_time,duration_time']
    result = json.loads(command([*args,'-of','json',str(path)]))
    stream = result['streams'][0]
    if packets:
        samples = [pkt for pkt in result['packets'] if 'pts_time' in pkt]
        start = min(float(p['pts_time']) for p in samples)
        end = max(float(p['pts_time'])+float(p.get('duration_time') or 0) for p in samples)
        stream.update(first_pts=start, last_end=end, duration=end-start)
    return stream


def decoded(path):
    frame_bytes = 32*24
    raw = command(['ffmpeg','-nostdin','-v','error','-xerror','-threads','1','-i',str(path),
           '-map','0:v:0','-vf','scale=32:24,format=gray','-filter_threads','1','-fps_mode','passthrough',
           '-threads','1','-f','rawvideo','-'],True)
    if len(raw)<frame_bytes or len(raw)%frame_bytes:
        raise ValueError('Niepełna końcowa klatka')
    return len(raw)//frame_bytes, raw[-frame_bytes:]


def inspect_video(path):
    try:
        import av
    except ImportError:
        stream=info(path,True)
        count,last=decoded(path)
        return stream,count,last
    with av.open(str(path)) as container:
        video=container.streams.video[0]
        codec=video.codec_context
        codec.thread_count=1
        codec.options={'err_detect':'explode'}
        first=end=None
        count=0
        frame=None
        for frame in container.decode(video):
            if frame.is_corrupt or frame.pts is None:
                raise ValueError('Uszkodzona klatka lub brak czasu prezentacji')
            moment=float(frame.pts*frame.time_base)
            if first is None:
                first=moment
            end=moment+float((frame.duration or 0)*frame.time_base)
            count+=1
        if not count:
            raise ValueError('Brak klatek obrazu')
        gray=frame.reformat(width=32,height=24,format='gray').planes[0]
        pixels=bytes(gray)
        last=b''.join(pixels[i*gray.line_size:i*gray.line_size+32] for i in range(24))
        stream={'width':codec.width,'height':codec.height,'codec_name':codec.name,
                'audio_streams':len(container.streams.audio),'first_pts':first,'last_end':end,'duration':end-first}
        return stream,count,last


def relative(folder,path):
    return str(path.relative_to(folder))


def lossless_png(folder,digest,image,details):
    from PIL import Image
    directory=folder/'web'/digest[:2]
    directory.mkdir(parents=True,exist_ok=True)
    dst=directory/(digest+'.png')
    with tempfile.NamedTemporaryFile(suffix='.png',dir=directory,delete=False) as f:
        tmp=Path(f.name)
    try:
        image.save(tmp,'PNG')
        with Image.open(tmp) as result:
            if result.size!=image.size or result.mode!=image.mode or result.tobytes()!=image.tobytes():
                raise ValueError('Zmiana pikseli po konwersji do PNG')
        tmp.replace(dst)
        return dst,dict(details,change='PNG bez utraty pikseli')
    finally:
        tmp.unlink(missing_ok=True)


def convert(folder, entry, name, original, digest):
    ext = Path(name).suffix.lower()
    if ext in ('.jpg','.jpeg'):
        try:
            from PIL import Image
        except ImportError:
            pass
        else:
            with Image.open(original) as image:
                codec=image.format
                image.verify()
            with Image.open(original) as image:
                image.load()
                dimensions={'codec_name':codec,'width':image.width,'height':image.height}
                details={'source':dimensions,'frames':getattr(image,'n_frames',1),'decoder':'Pillow'}
                if codec in ('JPEG','MPO'):
                    return original, details
                if codec not in ('AVIF','WEBP','PNG','BMP') or details['frames']!=1:
                    raise ValueError(f'Nieobsługiwany format obrazu {codec}')
                return lossless_png(folder,digest,image,details)
    if ext in ('.jpg','.jpeg'):
        src = info(original)
        pre_frames,_ = decoded(original)
        if src['codec_name']=='mjpeg' and pre_frames>=1:
            return original, {'source':src,'frames':pre_frames,'decoder':'ffmpeg'}
        if src['codec_name'] not in ('av1','webp','png','bmp') or pre_frames!=1:
            raise ValueError('Niezgodny typ obrazu')
        directory=folder/'web'/digest[:2]
        directory.mkdir(parents=True,exist_ok=True)
        dst=directory/(digest+'.png')
        with tempfile.NamedTemporaryFile(suffix='.png',dir=directory) as tmp:
            command(['ffmpeg','-nostdin','-v','error','-y','-i',str(original),'-frames:v','1',tmp.name])
            result=info(tmp.name)
            count,last=decoded(tmp.name)
            if (src['width'],src['height'],1)!=(result['width'],result['height'],count):
                raise ValueError('Niezgodne wymiary kopii PNG')
            shutil.copyfile(tmp.name,dst)
        return dst, {'source':src,'frames':1,'decoder':'ffmpeg','change':'PNG'}
    if ext!='.wmv':
        raise ValueError('Nieobsługiwany format '+ext)
    src,pre_frames,pre_end=inspect_video(original)
    if src['codec_name'] not in ('wmv1','wmv2','wmv3','vc1','msmpeg4v3','msmpeg4'):
        raise ValueError('Nieznany kodek źródłowy '+src['codec_name'])
    outdir = folder/'web'/digest[:2]
    outdir.mkdir(parents=True,exist_ok=True)
    destination = outdir/(digest+'.mp4')
    handle, tmp = tempfile.mkstemp(suffix='.mp4',dir=outdir)
    os.close(handle)
    tmp = Path(tmp)
    try:
        # Even dimensions are obtained by padding at most one row/column without cropping.
        encoder=['-threads','2','-c:v','libx264','-preset','veryfast','-crf','20']
        if os.environ.get('PRAWKO_VIDEO_ENCODER')=='videotoolbox':
            encoder=['-c:v','h264_videotoolbox','-q:v','80','-profile:v','main']
        command(['ffmpeg','-nostdin','-y','-v','error','-xerror','-threads','1','-i',str(original),
            '-map','0:v:0','-map','0:a?','-filter_threads','1','-vf','pad=ceil(iw/2)*2:ceil(ih/2)*2',
            '-fps_mode','passthrough','-enc_time_base','demux',*encoder,
            '-pix_fmt','yuv420p','-af','aresample=async=1','-c:a','aac','-movflags','+faststart',str(tmp)])
        web,post_frames,post_end=inspect_video(tmp)
        if web.get('audio_streams')!=src.get('audio_streams'):
            raise ValueError('Niezgodna liczba ścieżek dźwiękowych')
        mad = sum(abs(a-b) for a,b in zip(pre_end,post_end))/len(pre_end)
        if web['codec_name']!='h264' or post_frames!=pre_frames or mad>8:
            raise ValueError(f'Kontrola końcowej klatki: {pre_frames} → {post_frames}, MAE={mad:.2f}')
        if web['width']!=(src['width']+1)//2*2 or web['height']!=(src['height']+1)//2*2:
            raise ValueError('Niezgodny kadr')
        if abs(web['duration']-src['duration'])>0.25:
            raise ValueError(f"Niezgodny czas materiału: {src['duration']} → {web['duration']}")
        tmp.replace(destination)
        return destination, {'source':src,'web':web,'encoder':encoder,'frames':pre_frames,'last_frame_mae':round(mad,3),'decoder':'ffmpeg'}
    finally:
        tmp.unlink(missing_ok=True)


def process(folder,name,entry,archive):
    tmpdir = folder/'staging'
    tmpdir.mkdir(parents=True,exist_ok=True)
    ext = Path(name).suffix.lower()
    handle, temp = tempfile.mkstemp(suffix=ext,dir=tmpdir)
    tmp = Path(temp)
    try:
        with os.fdopen(handle,'wb') as output, archive.open(entry['member']) as stream:
            shutil.copyfileobj(stream, output, length=1024**2)
        digest = sha(tmp)
        origdir = folder/'original'/digest[:2]
        origdir.mkdir(parents=True,exist_ok=True)
        original = origdir/(digest+ext)
        tmp.replace(original)
        web, details = convert(folder,entry,name,original,digest)
        details.update(member=entry['member'])
        return (name,entry['fingerprint'],digest,digest if web==original else sha(web),web.stat().st_size,
                relative(folder,original),relative(folder,web),js(details))
    finally:
        tmp.unlink(missing_ok=True)


def prepare_media(folder, zips, workers=4, force=False, names=None):
    folder = Path(folder)
    idx,_ = members(zips)
    db = database(folder)
    try:
        active = db.execute("""SELECT * FROM assets WHERE name IN (SELECT media FROM questions WHERE active=1)""").fetchall()
        queue = []
        for row in active:
            name = row['name']
            if name not in idx or (names is not None and name not in names):
                continue
            if row['fingerprint']!=idx[name]['fingerprint']:
                raise ValueError('Zaimportuj najpierw manifest(y) archiwów dla bieżącego katalogu.')
            if not force and row['status']=='ready':
                web=folder/row['path']
                original=folder/row['original_path']
                if (web.is_file() and original.is_file() and web.stat().st_size==row['bytes']
                        and sha(web)==row['web_sha256'] and (original==web or sha(original)==row['sha256'])):
                    continue
                with db:
                    db.execute("UPDATE assets SET status='error',details=? WHERE name=?",
                               (js({'error':'Plik cache nie jest zgodny z zapamiętaną sumą'}),name))
            queue.append(name)
        queue.sort(key=lambda name:name.lower().endswith('.wmv'))
        with ExitStack() as stack:
            opened={str(p):stack.enter_context(zipfile.ZipFile(p)) for p in zips}
            executor=stack.enter_context(concurrent.futures.ThreadPoolExecutor(workers))
            jobs = {executor.submit(process,folder,n,idx[n],opened[idx[n]['archive']]):n for n in queue}
            failed=[]
            for count,job in enumerate(concurrent.futures.as_completed(jobs),1):
                name=jobs[job]
                try:
                    record=job.result()
                except Exception as err:
                    failed.append(name)
                    db.execute("UPDATE assets SET status='error', details=? WHERE name=? AND fingerprint=?",
                               (js({'error':str(err)}),name,idx[name]['fingerprint']))
                    print(name,err,flush=True)
                else:
                    with db:
                        db.execute('INSERT OR REPLACE INTO asset_versions VALUES(?,?,?,?,?,?,?,?)',record)
                        db.execute("""UPDATE assets SET sha256=?,web_sha256=?,bytes=?,original_path=?,path=?,details=?,
                            status='ready' WHERE name=? AND fingerprint=?""",record[2:]+record[:2])
                db.commit()
                if count%50==0:
                    write_report(folder,db)
                    print(f'{count}/{len(queue)}; błędy: {len(failed)}',flush=True)
        write_report(folder,db)
        return failed
    finally:
        db.close()


if __name__=='__main__':
    import argparse
    parser=argparse.ArgumentParser()
    parser.add_argument('archives',nargs='+')
    parser.add_argument('--data',default='data')
    parser.add_argument('--workers',type=int,default=5)
    parser.add_argument('--force',action='store_true')
    a=parser.parse_args()
    raise SystemExit(bool(prepare_media(a.data,a.archives,a.workers,a.force)))
