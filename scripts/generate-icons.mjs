// Clean Scroll W7 - deterministic icon source; no external packages.
// Usage: node scripts/generate-icons.mjs [--check]
// Small frames: Windows 32-bit DIB with alpha and mask. Large: RGBA PNG.
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, resolve } from 'node:path';
function makeIcon(variant, sizes) {
  function concat(...parts) {
    const out=new Uint8Array(parts.reduce((n,p)=>n+p.length,0));
    let offset=0; for(const p of parts){out.set(p,offset);offset+=p.length;} return out;
  }
  function u32be(n){return Uint8Array.of(n>>>24,n>>>16,n>>>8,n);}
  function crc(data){let c=0xffffffff;for(const b of data){c^=b;for(let i=0;i<8;i++)c=(c>>>1)^((c&1)?0xedb88320:0);}return (c^0xffffffff)>>>0;}
  function chunk(type,data){const bytes=concat(Uint8Array.from([...type].map(x=>x.charCodeAt(0))),data);return concat(u32be(data.length),bytes,u32be(crc(bytes)));}
  function deflate(data){
    const out=[0x78,0x01];let current=0,bits=0;
    function write(v,n){for(let i=0;i<n;i++){current|=((v>>>i)&1)<<bits;if(++bits===8){out.push(current);current=bits=0;}}}
    function code(v,n){let rev=0;for(let i=0;i<n;i++)rev=(rev<<1)|((v>>>i)&1);write(rev,n);}
    function symbol(s){if(s<=143)code(0x30+s,8);else if(s<=255)code(0x190+s-144,9);else if(s<=279)code(s-256,7);else code(0xc0+s-280,8);}
    const bases=[3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258];
    const extras=[0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0];
    write(1,1);write(1,2);
    for(let i=0;i<data.length;){
      let len=0;if(i>0&&data[i]===data[i-1]){while(len<258&&i+len<data.length&&data[i+len]===data[i-1])len++;}
      if(len>=3){let j=bases.length-1;while(bases[j]>len)j--;symbol(257+j);write(len-bases[j],extras[j]);code(0,5);i+=len;}
      else {symbol(data[i]);i++;}
    }
    symbol(256);if(bits)out.push(current);
    let a=1,b=0;for(const v of data){a=(a+v)%65521;b=(b+a)%65521;}
    return concat(Uint8Array.from(out),u32be((b<<16)|a));
  }
  function png(size,rgba){
    const scan=new Uint8Array(size*(size*4+1));
    for(let y=0;y<size;y++){const p=y*(size*4+1);scan[p]=1;for(let x=0;x<size*4;x++){let q=y*size*4+x;scan[p+x+1]=(rgba[q]-(x>=4?rgba[q-4]:0)+256)&255;}}
    const header=concat(u32be(size),u32be(size),Uint8Array.of(8,6,0,0,0));
    return concat(Uint8Array.of(137,80,78,71,13,10,26,10),chunk("IHDR",header),chunk("IDAT",deflate(scan)),chunk("IEND",new Uint8Array()));
  }
  function dib(size,rgba){
    const stride=Math.ceil(size/32)*4;const out=new Uint8Array(40+size*size*4+stride*size);const dv=new DataView(out.buffer);
    dv.setUint32(0,40,true);dv.setInt32(4,size,true);dv.setInt32(8,size*2,true);dv.setUint16(12,1,true);dv.setUint16(14,32,true);dv.setUint32(20,size*size*4,true);
    for(let y=0;y<size;y++)for(let x=0;x<size;x++){let src=(y*size+x)*4,dst=40+((size-1-y)*size+x)*4;out.set([rgba[src+2],rgba[src+1],rgba[src],rgba[src+3]],dst);if(!rgba[src+3])out[40+size*size*4+(size-1-y)*stride+(x>>3)]|=128>>(x&7);}
    return out;
  }
  function curve(p0,p1,p2,p3){
    return Array.from({length:25},(_,i)=>{const t=i/24,u=1-t;return [u*u*u*p0[0]+3*u*u*t*p1[0]+3*u*t*t*p2[0]+t*t*t*p3[0],u*u*u*p0[1]+3*u*u*t*p1[1]+3*u*t*t*p2[1]+t*t*t*p3[1]];});
  }
  const upper=[...curve([72,29],[59,22],[41,24],[33,35]),...curve([33,35],[24,47],[35,54],[50,54]).slice(1)];
  const lower=[...curve([50,54],[64,54],[77,58],[72,70]),...curve([72,70],[66,84],[46,86],[28,77]).slice(1)];
  function dist2(x,y,path){let best=1e9;for(let i=1;i<path.length;i++){const [a,b]=path[i-1],[c,d]=path[i],dx=c-a,dy=d-b;const t=Math.max(0,Math.min(1,((x-a)*dx+(y-b)*dy)/(dx*dx+dy*dy||1)));const r=(x-a-t*dx)**2+(y-b-t*dy)**2;if(r<best)best=r;}return best;}
  function rounded(x,y,l,t,r,b,rad){const dx=Math.max(l+rad-x,0,x-r+rad),dy=Math.max(t+rad-y,0,y-b+rad);return dx*dx+dy*dy<=rad*rad;}
  const bg=[28,35,39], edge=[77,91,94], cream=[241,246,242], mint=[111,221,181], pause=[183,195,191];
  function raster(size){
    const rgba=new Uint8Array(size*size*4),samples=size<=64?4:2;
    for(let y=0;y<size;y++)for(let x=0;x<size;x++){
      let total=[0,0,0],n=0;
      for(let sy=0;sy<samples;sy++)for(let sx=0;sx<samples;sx++){
        const xx=(x+(sx+.5)/samples)*100/size,yy=(y+(sy+.5)/samples)*100/size;
        if(!rounded(xx,yy,5,5,95,95,23))continue;
        let c=rounded(xx,yy,6.6,6.6,93.4,93.4,21.4)?bg:edge;
        if(variant==="paused"){
          if(rounded(xx,yy,32,28,44,72,5)||rounded(xx,yy,56,28,68,72,5))c=pause;
        }else{
          if(dist2(xx,yy,upper)<=6.4**2)c=cream;
          if(dist2(xx,yy,lower)<=6.4**2)c=mint;
        }
        total[0]+=c[0];total[1]+=c[1];total[2]+=c[2];n++;
      }
      const i=(y*size+x)*4;if(n){for(let j=0;j<3;j++)rgba[i+j]=Math.round(total[j]/n);rgba[i+3]=Math.round(n*255/(samples*samples));}
    }
    return rgba;
  }
  const frames=sizes.map(s=>({s,bytes:s<=48?dib(s,raster(s)):png(s,raster(s))}));
  const header=new Uint8Array(6+16*frames.length);const dv=new DataView(header.buffer);dv.setUint16(2,1,true);dv.setUint16(4,frames.length,true);
  let offset=header.length;
  for(let i=0;i<frames.length;i++){const {s,bytes}=frames[i],p=6+i*16;header[p]=s===256?0:s;header[p+1]=header[p];dv.setUint16(p+4,1,true);dv.setUint16(p+6,32,true);dv.setUint32(p+8,bytes.length,true);dv.setUint32(p+12,offset,true);offset+=bytes.length;}
  return concat(header,...frames.map(f=>f.bytes));
}
const root=resolve(dirname(fileURLToPath(import.meta.url)),'..');
const files=[['clean-scroll.ico',makeIcon('flow',[16,20,24,32,40,48,64,96,128,256])],['clean-scroll-paused.ico',makeIcon('paused',[16,20,24,32,40,48,64])]];
for(const [file,bytes] of files){
  const path=resolve(root,file);
  if(process.argv.includes('--check')){
    if(!readFileSync(path).equals(Buffer.from(bytes)))throw new Error('Generated icon mismatch: '+file);
  } else writeFileSync(path,bytes);
  console.log(file+': '+bytes.length+' bytes');
}
