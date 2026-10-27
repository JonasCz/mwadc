import struct, sys
regn = {0:"CRC",1:"FAR",4:"CMD",0xC:"IDCODE",0x10:"WBSTAR",0x11:"TIMER"}
cmdn = {0xF:"IPROG",7:"RCRC",0:"NULL"}
for fn in sys.argv[1:]:
    d = open(fn,"rb").read()
    print("== %s len=%d" % (fn.split('/')[-1], len(d)))
    # print as big-endian words
    for off in range(0, min(len(d),64), 4):
        w = struct.unpack_from(">I", d, off)[0]
        line = "  0x%02x: %08x" % (off, w)
        typ = w>>29
        if typ==1:
            op=(w>>27)&3; reg=(w>>13)&0x3fff; wc=w&0x7ff
            line += "  T1 op=%d reg=%s wc=%d" % (op, regn.get(reg,hex(reg)), wc)
        print(line)
