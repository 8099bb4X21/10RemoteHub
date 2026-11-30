#!/usr/bin/env python3
"""Reassemble H2-framed mSBC voice from a ble_sniff raw dump (REMOTEHUB_BLE_SNIFF_RAW) and report
sequence continuity / frame timing. Usage: ble_sniff_msbc.py <raw.txt> <out.msbc>;
then: ffmpeg -f sbc -i out.msbc out.wav"""
import sys
lines=[l.split() for l in open(sys.argv[1]) if l.strip()]
for t,h,x in lines:
    if h in ('0027','0035','0084'): print('ctl',t,h,x)
voice=[(float(t),h,bytes.fromhex(x.rstrip('…'))) for t,h,x in lines if h in ('0039','003d','0041')]
print('voice ntf',len(voice),'span %.2fs'%(voice[-1][0]-voice[0][0]))
# reassemble: frames start with 01 x8 ad
frames=[];cur=None;order=[]
for t,h,b in voice:
    if len(b)>=3 and b[0]==0x01 and (b[1]&0x0f)==0x08 and b[2]==0xad:
        if cur: frames.append(cur)
        cur=[t,h,bytearray(b)]
    elif cur and cur[1]==h: cur[2]+=b
    else: print('orphan',t,h,b.hex()[:16])
if cur: frames.append(cur)
print('frames',len(frames),'lens',sorted(set(len(f[2]) for f in frames)))
seq={0x08:0,0x38:1,0xc8:2,0xf8:3}
gaps=0
for a,b in zip(frames,frames[1:]):
    if (seq[a[2][1]]+1)%4!=seq[b[2][1]]: gaps+=1
print('H2 sequence breaks',gaps)
hs=[f[1] for f in frames[:12]]; print('handle order',hs)
dt=[b[0]-a[0] for a,b in zip(frames,frames[1:])]
print('frame dt ms median %.1f min %.1f max %.1f'%(sorted(dt)[len(dt)//2]*1000,min(dt)*1000,max(dt)*1000))
out=open(sys.argv[2],'wb')
for f in frames: out.write(bytes(f[2][2:2+57]))
print('wrote',len(frames)*57,'bytes msbc')
