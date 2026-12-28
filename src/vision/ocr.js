ObjC.import('Foundation')
ObjC.import('Vision')
function run(){
  const input=$.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile
  const request=$.VNRecognizeTextRequest.alloc.init
  request.recognitionLanguages=$(['en-US','zh-Hans'])
  request.usesLanguageCorrection=false
  const handler=$.VNImageRequestHandler.alloc.initWithDataOptions(input,$({}))
  const error=Ref()
  if(!handler.performRequestsError($.NSArray.arrayWithObject(request),error)) throw Error('vision recognition failed')
  const results=request.results
  let out=[]
  for(let i=0;i<results.count;i++){
    const item=results.objectAtIndex(i)
    const candidate=item.topCandidates(1).firstObject
    const r=item.boundingBox
    out.push([ObjC.unwrap(candidate.string),r.origin.x,1-r.origin.y-r.size.height,r.size.width,r.size.height])
  }
  return JSON.stringify(out)
}
