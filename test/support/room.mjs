import { createServer } from 'node:http'
import { once } from 'node:events'
import { PNG } from 'pngjs'
import { spawn } from 'node:child_process'

// 只把像素送入解码器。命中区域属于夹具，运行时无法查询。
const font = {
  L:'44447',I:'72227',V:'55552',E:'74747',S:'74317',H:'55755',O:'75557',
  P:'75744',C:'74447',A:'25755',B:'65656',T:'72222',R:'75765',
  X:'55255',M:'57755',U:'55557',D:'65556',N:'57775'
}
export function room(page) {
  const img=new PNG({width:320,height:480})
  const fill=(x,y,w,h,color)=>{
    for(let v=y;v<y+h;v++)for(let u=x;u<x+w;u++) img.data.writeUInt32BE(color,(v*320+u)*4)
  }
  const label=(x,y,str,size,color)=>{
    for (const letter of str){
      for(const [row,bits] of [...font[letter]].entries())for(let i=0;i<3;i++){
        if(Number(bits)&(4>>i)) fill(x+i*size,y+row*size,size,size,color)
      }
      x+=size*4
    }
  }
  const ink=0x112544ff, white=0xffffffff
  fill(0,0,320,480,0xe8f0f8ff)
  fill(16,20,108,42,0xdd2045ff)
  label(29,28,'LIVE',5,white)
  if(page===0){
    fill(24,98,272,165,0xa2c9e4ff)
    fill(107,128,106,135,ink)
    label(130,172,'TOP',5,white)
    fill(160,384,144,72,ink)
    label(186,405,'SHOP',6,white)
  }else{
    fill(0,90,320,390,white)
    fill(176,100,128,55,ink)
    label(191,115,'CLOSE',5,white)
    for(const [i,item] of (page===1?['A','B']:['C','D']).entries()){
      const y=185+134*i
      fill(24,y,272,112,i?0xfbd68aff:0x9edfcfff)
      fill(36,y+16,70,80,ink)
      label(55,y+30,item,10,white)
      label(140,y+40,'ITEM'+item,6,ink)
    }
  }
  return PNG.sync.write(img)
}

export async function roomFrames(state){
  const images=await Promise.all([0,1,2].map(async page=>{
    const child=spawn('ffmpeg',['-v','error','-f','rawvideo','-pix_fmt','rgba','-s','320x480','-i','pipe:0','-frames:v','1','-threads','1','-q:v','2','-c:v','mjpeg','-f','image2pipe','pipe:1'])
    const buffers=[]
    child.stdout.on('data',part=>buffers.push(part))
    child.stdin.end(PNG.sync.read(room(page)).data)
    if ((await once(child,'close'))[0]) throw Error('room_encode_failed')
    return Buffer.concat(buffers)
  }))
  state.page=0
  state.onTap=()=>{
    const {x,y}=state.tapArgs
    if(state.page===0&&x>=.5&&x<.95&&y>=.8&&y<=.95)state.page=1
    else if(state.page===2&&x>=.55&&x<.95&&y>.20&&y<.33)state.page=0
    else state.miss=true
  }
  state.onSwipe=({fromX,fromY,toY})=>{
    if(state.page===1&&fromX>.1&&fromX<.9&&fromY>toY&&toY>.32)state.page=2
    else state.miss=true
  }
  return images
}

export async function roomStream(t,state){
  const images=(await roomFrames(state)).map(bytes=>Buffer.concat([
    Buffer.from('--BoundaryString\r\nContent-type: image/jpeg\r\nContent-Length: '+bytes.length+'\r\n\r\n'),
    bytes,Buffer.from('\r\n')
  ]))
  const server=createServer((req,res)=>{
    res.writeHead(200,{'Content-Type':'multipart/x-mixed-replace; boundary=BoundaryString'})
    const timer=setInterval(()=>res.write(images[state.page]),40)
    res.on('close',()=>clearInterval(timer))
  })
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  t.after(()=>server.close())
  return 'http://127.0.0.1:'+server.address().port
}
