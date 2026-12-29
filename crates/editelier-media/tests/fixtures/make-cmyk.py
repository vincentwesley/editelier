# Makes cmyk.jpg and ycck.jpg (our own test pictures): a tiny CMYK profile with soft inks, five patches, and the
# YCCK twin. Needs Pillow and ImageMagick: python3 make-cmyk.py
import struct, io, subprocess, numpy as np
from PIL import Image, ImageCms
srgb=ImageCms.createProfile('sRGB'); lab=ImageCms.createProfile('LAB')
def lab8(rgb):
    i=Image.new('RGB',(1,1),rgb); L,a,b=ImageCms.profileToProfile(i,srgb,lab,outputMode='LAB').getpixel((0,0))
    return bytes([L,a,b])
clut=b''
for c in (0,1):
  for m in (0,1):
    for y in (0,1):
      for k in (0,1):
        # deliberately soft inks (like print): full ink leaves some light
        t=lambda ink:int(round(255*(1-0.8*ink)*(1-0.9*k))); clut+=lab8((t(c),t(m),t(y)))
iden=bytes(range(256))
mft=b'mft1'+b'\0'*4+bytes([4,3,2,0])+b''.join(struct.pack('>i',v) for v in (65536,0,0,0,65536,0,0,0,65536))+iden*4+clut+iden*3
def tag_desc(s): s=s.encode()+b'\0'; return b'desc\0\0\0\0'+struct.pack('>I',len(s))+s+b'\0'*(4+4+2+1+67)
xyz=lambda *v: b'XYZ \0\0\0\0'+b''.join(struct.pack('>i',round(x*65536)) for x in v)
tags=[(b'desc',tag_desc('Editelier test inks')),(b'cprt',b'text\0\0\0\0CC0\0'),(b'wtpt',xyz(0.9642,1,0.8249)),(b'A2B0',mft)]
off=128+4+12*len(tags); body=b''; tab=struct.pack('>I',len(tags))
for n,d in tags:
    d+=b'\0'*(-len(d)%4); tab+=n+struct.pack('>II',off+len(body),len(d)); body+=d
size=off+len(body)
hdr=struct.pack('>I4sI4s4s4s',size,b'\0\0\0\0',0x02100000,b'prtr',b'CMYK',b'Lab ')+struct.pack('>6H',2026,12,30,0,0,0)+b'acsp'+b'\0'*4+b'\0'*4+b'\0'*4+b'\0'*4+b'\0'*8+struct.pack('>I',0)+b''.join(struct.pack('>i',round(x*65536)) for x in (0.9642,1,0.8249))+b'\0'*4
hdr+=b'\0'*(128-len(hdr)); icc=hdr+tab+body
inks=[(0,0,0,0),(0,255,255,0),(255,0,255,0),(0,0,0,255),(0,60,90,0)]
a=np.zeros((16,80,4),np.uint8)
for i,k in enumerate(inks): a[:,i*16:i*16+16]=k
im=Image.fromarray(a,'CMYK'); D=__file__.rsplit('/',1)[0]+'/'
import os; os.makedirs(D,exist_ok=True)
im.save(D+'cmyk.jpg',quality=95,icc_profile=icc)
subprocess.run(['convert',D+'cmyk.jpg','-quality','95',D+'ycck.jpg'],check=True)
p=ImageCms.ImageCmsProfile(io.BytesIO(icc))
for f in ('cmyk','ycck'):
    i=Image.open(D+f+'.jpg'); print(f,i.mode,i.info.get('adobe_transform'),len(i.info.get('icc_profile',b'')),os.path.getsize(D+f+'.jpg'))
    q=ImageCms.profileToProfile(i,p,srgb,outputMode='RGB'); print([q.getpixel((8+16*k,8)) for k in range(5)])
