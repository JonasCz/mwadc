import struct, sys
d = open(sys.argv[1], "rb").read()
SYNC = bytes.fromhex("aa995566")
i = d.find(SYNC)
print("file len=0x%x  sync@0x%x  pre-sync bytes: %s" % (len(d), i, d[max(0,i-16):i].hex()))
p = i + 4
regn = {0:"CRC",1:"FAR",2:"FDRI",3:"FDRO",4:"CMD",5:"CTL0",6:"MASK",7:"STAT",
        8:"LOUT",9:"COR0",0xA:"MFWR",0xB:"CBC",0xC:"IDCODE",0xD:"AXSS",0xE:"COR1",
        0x10:"WBSTAR",0x11:"TIMER",0x16:"BOOTSTS",0x18:"CTL1"}
cmdn = {0:"NULL",1:"WCFG",2:"MFW",3:"DGHIGH/LFRM",4:"RCFG",5:"START",6:"RCAP",7:"RCRC",
        8:"AGHIGH",9:"SWITCH",0xA:"GRESTORE",0xB:"SHUTDOWN",0xC:"GCAPTURE",0xD:"DESYNC",
        0xF:"IPROG",0x10:"CRCC",0x11:"LTIMER"}
cnt = 0
while p < i + 4000 and p + 4 <= len(d):
    w = struct.unpack_from(">I", d, p)[0]; p += 4
    typ = w >> 29
    if typ == 1:
        op = (w >> 27) & 3; reg = (w >> 13) & 0x3fff; wc = w & 0x7ff
        opn = {0:"nop",1:"rd",2:"wr",3:"?"}[op]
        vals = []
        for k in range(wc):
            if p+4<=len(d):
                vals.append(struct.unpack_from(">I", d, p)[0]); p += 4
        rn = regn.get(reg, "0x%x" % reg)
        extra = ""
        if rn == "CMD" and vals: extra = " cmd=%s" % cmdn.get(vals[0], hex(vals[0]))
        if vals: print("  T1 %s %-8s wc=%d vals=%s%s" % (opn, rn, wc, [hex(v) for v in vals], extra))
        elif op==0: pass
        else: print("  T1 %s %-8s wc=0" % (opn, rn))
    elif typ == 2:
        wc = w & 0x7ffffff
        print("  T2 wordcount=0x%x (payload follows)" % wc)
        break
    else:
        pass
    cnt += 1
    if cnt > 400: break
