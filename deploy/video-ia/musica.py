# Colchón musical suave hecho a mano (senos con armónicos suaves): libre de derechos.
import math, wave, struct, sys
SR=32000; DUR=80.0
def f(n): return 440*2**((n-69)/12)
# Do - La m - Fa - Sol, 4 s cada acorde, notas graves y suaves
acordes=[[48,55,60,64],[45,52,57,60],[41,48,53,57],[43,50,55,59]]
N=int(SR*DUR); out=[]
for i in range(N):
    t=i/SR; k=int(t//4)%4; pos=(t%4)/4
    # fundido entre acordes
    prev=acordes[(k-1)%4]; cur=acordes[k]
    w=min(1,pos*4)
    s=0
    for notas,g in ((cur,w),(prev,1-w)):
        if g<=0: continue
        for n in notas:
            fr=f(n); s+=g*(math.sin(2*math.pi*fr*t)+0.25*math.sin(4*math.pi*fr*t+0.3))*(0.85+0.15*math.sin(2*math.pi*0.2*t+n))
    # una nota aguda tranquila cada 2 s (arpegio lento)
    a=cur[(int(t//1))%4]+24; fa=(t%1)
    s+=0.55*math.sin(2*math.pi*f(a)*t)*math.exp(-fa*3.2)
    env=min(1,t/2.5)*min(1,(DUR-t)/3)
    out.append(int(max(-1,min(1,s*0.06*env))*32767))
w=wave.open(sys.argv[1],'wb'); w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
w.writeframes(struct.pack('<%dh'%N,*out)); w.close()
