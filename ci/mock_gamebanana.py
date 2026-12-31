# A stand-in for GameBanana's API, shaped after what Deadlock Mod Manager reads.
import http.server, json, hashlib, zipfile, io, struct, os, sys, urllib.parse as up
B='http://127.0.0.1:8765'
def vpk(p):
    d,f=p.rsplit('/',1); n,e=f.rsplit('.',1)
    t=e.encode()+b'\0'+d.encode()+b'\0'+n.encode()+b'\0'+struct.pack('<IHHIIH',0,0,0x7fff,0,0,0xffff)+b'\0\0\0'
    return struct.pack('<III',0x55aa1234,1,len(t))+t
def zipped(path):
    b=io.BytesIO()
    with zipfile.ZipFile(b,'w') as z: z.writestr(zipfile.ZipInfo('pak01_dir.vpk'),vpk(path))
    return b.getvalue()
def png(w,h):
    import zlib
    raw=b''.join(b'\0'+bytes((200-y*2,90,60+y*3))*w for y in range(h))
    c=lambda t,d: struct.pack('>I',len(d))+t+d+struct.pack('>I',zlib.crc32(t+d))
    return b'\x89PNG\r\n\x1a\n'+c(b'IHDR',struct.pack('>IIBBBBB',w,h,8,2,0,0,0))+c(b'IDAT',zlib.compress(raw))+c(b'IEND',b'')
PNG=png(100,56)
FILES={1:zipped('models/heroes_staging/haze/v1.vmdl_c'),2:zipped('models/heroes_staging/haze/v2.vmdl_c'),3:zipped('panorama/a.vtex_c')}
def fileinfo(i,name,date): return {"_idRow":i,"_sFile":name,"_nFilesize":len(FILES[i]),"_sDownloadUrl":f"{B}/dl/{i}","_sMd5Checksum":hashlib.md5(FILES[i]).hexdigest(),"_tsDateAdded":date,"_sDescription":""}
NAMES=["Cyber Haze","Clean Ability Icons","Rainy Rooftop Seven"]
def item(n):
    return {"_idRow":100+n,"_sModelName":"Mod","_sName":NAMES[n%3]+("" if n<3 else f" {n}"),"_aSubmitter":{"_sName":["kestrel","moth","ana"][n%3]},
      "_aRootCategory":{"_sName":["Skins","HUD","Skins"][n%3]},"_nLikeCount":12+n,"_nDownloadCount":4100-n*37,
      "_aPreviewMedia":{"_aImages":[{"_sBaseUrl":B+"/img","_sFile100":["100-1.jpg","100-2.jpg","100-3.png"][n%3]}]}}
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self,f,*a): sys.stderr.write(self.path+"\n")
    def send(self,body,ctype='application/json'):
        self.send_response(200); self.send_header('Content-Type',ctype); self.send_header('Content-Length',str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        u=up.urlparse(self.path); q=up.parse_qs(u.query); p=u.path.strip('/').split('/')
        J=lambda o:self.send(json.dumps(o).encode())
        updated=os.path.exists('updated')
        if p[0]=='img': return self.send(PNG,'image/png')
        if p[0]=='dl': return self.send(FILES[int(p[1])],'application/zip')
        if p[-1]=='Categories':
            if '_idCategoryRow' in q: return J([{"_idRow":50,"_sName":"Haze"},{"_idRow":51,"_sName":"Seven"}])
            return J([{"_idRow":10,"_sName":"HUD"},{"_idRow":11,"_sName":"Skins"}])
        if p[-1]=='Index':
            page=int(q['_nPage'][0]); recs=[item(n) for n in range((page-1)*20,(page-1)*20+20)]
            s=q.get('_aFilters[Generic_Name]',[''])[0].replace('contains,','').lower()
            if s: recs=[r for r in recs if s in r['_sName'].lower()]
            return J({"_aMetadata":{"_bIsComplete":page>=2 or bool(s)},"_aRecords":recs})
        n=int(p[-2])-100 if p[-2].isdigit() else 0
        files=[fileinfo(1,'haze.zip',1000)] if not updated else [fileinfo(2,'haze.zip',2000)]
        if n==1: files=[fileinfo(3,'icons_dark.zip',1000),fileinfo(3,'icons_light.zip',1000)]
        if p[-1]=='DownloadPage': return J({"_aFiles":files})
        if p[-1]=='ProfilePage':
            r=item(n); r.update({"_sDescription":"A recolour for Haze with brighter effects.","_sText":"<p>Replaces the default model.</p><ul><li>New textures</li><li>Matching icon</li></ul>","_aCategory":{"_sName":"Haze" if n!=1 else "HUD"},"_aFiles":files}); return J(r)
        if p[-1]=='Posts': return J({"_aRecords":[{"_aPoster":{"_sName":"Birch"},"_sText":"Looks great in game, thanks!"},{"_aPoster":{"_sName":"Lumen"},"_sText":"<p>Does it work with the latest patch?</p>"}]})
        self.send_response(404); self.end_headers()
http.server.ThreadingHTTPServer(('127.0.0.1',8765),H).serve_forever()
