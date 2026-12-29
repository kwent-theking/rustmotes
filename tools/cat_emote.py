"""Writes src/emotes/cat.json. Run from the repository's top folder."""
import json
moves=[]
def k(t,ease='EASEINOUTSINE',**parts): 
    for p,v in parts.items(): moves.append({"tick":t,"easing":ease,"turn":0,p:v})
L=104
R=lambda pitch,yaw,roll,bend:{"pitch":pitch,"yaw":yaw,"roll":roll,"bend":bend}
# paws up in front of the cheeks, mirrored
def paw(side,t,pitch,yaw,roll,bend,ease='EASEINOUTSINE'):
    s=1 if side=='r' else -1
    k(t,ease,**{('rightArm' if side=='r' else 'leftArm'):R(pitch,s*yaw,s*roll,bend)})
up=(-62,-22,0,-108); down=(-48,-22,0,-62)
paw('r',0,*up); paw('l',0,*up)
# knead: one paw beckons after the other, four times
for i in range(4):
    a,b=('r','l') if i%2==0 else ('l','r')
    t=i*10
    paw(a,t,*up); paw(a,t+5,*down); paw(a,t+10,*up)
paw('r',40,*up); paw('l',40,*up)
for i in range(5):
    k(i*10,head={"pitch":6 if i%2 else 0,"yaw":0,"roll":(14 if i%4==1 else -14 if i%4==3 else 0)})
    k(i*10,torso={"pitch":0,"yaw":0,"roll":(5 if i%4==1 else -5 if i%4==3 else 0)})
    k(i*10,body={"x":(0.05 if i%4==1 else -0.05 if i%4==3 else 0),"y":0,"z":0,"pitch":0,"yaw":0,"roll":0})
# washes its face with the right paw
paw('l',48,-20,-4,0,-40)
for i in range(3):
    t=48+i*8
    paw('r',t,-104,-38,0,-92); paw('r',t+4,-84,-34,0,-104)
    k(t,head={"pitch":16,"yaw":-8,"roll":16}); k(t+4,head={"pitch":24,"yaw":-14,"roll":22})
paw('r',72,-104,-38,0,-92)
k(72,head={"pitch":16,"yaw":-8,"roll":16})
# and meows at the sky
paw('r',80,14,0,8,-14,'EASEOUTBACK'); paw('l',80,14,0,8,-14,'EASEOUTBACK')
k(80,'EASEOUTBACK',head={"pitch":-34,"yaw":0,"roll":0})
k(83,head={"pitch":-28,"yaw":0,"roll":0}); k(86,head={"pitch":-36,"yaw":0,"roll":0}); k(92,head={"pitch":-32,"yaw":0,"roll":0})
paw('r',92,14,0,8,-14); paw('l',92,14,0,8,-14)
k(72,body={"x":0,"y":0,"z":0,"pitch":0,"yaw":0,"roll":0}); k(78,body={"x":0,"y":-0.06,"z":0,"pitch":0,"yaw":0,"roll":0}); 
k(82,'EASEOUTBACK',body={"x":0,"y":0.03,"z":0,"pitch":0,"yaw":0,"roll":0}); k(92,body={"x":0,"y":0,"z":0,"pitch":0,"yaw":0,"roll":0})
paw('r',L,*up); paw('l',L,*up)
k(L,head={"pitch":0,"yaw":0,"roll":0}); k(L,torso={"pitch":0,"yaw":0,"roll":0})
d={"version":3,"name":{"translate":"rustmotes.emote.cat.name"},"author":"Rustmotes","description":{"translate":"rustmotes.emote.cat.description"},
"uuid":"ca7ca7ca-0000-4e0e-8e0e-c47c47c47c47",
"emote":{"isLoop":"true","returnTick":0,"beginTick":0,"endTick":L,"stopTick":L,"previewTick":5,"degrees":True,"moves":moves}}
json.dump(d,open('src/emotes/cat.json','w'),indent=1)
