import struct, sys, os

INFO_FMT = "<IIHHHBBI64s64sHBBBBBBB"
INFO_LEN = struct.calcsize(INFO_FMT)      # 157 = 0x9d
SEC_FMT  = "<16sIII"
SEC_LEN  = struct.calcsize(SEC_FMT)       # 28 = 0x1c

def parse(path, outdir, extract=False):
    d = open(path, "rb").read()
    (magic, cksum, ver, cbHeader, pid, hwv, fwid, fwver,
     pname, fname, yr, mo, da, hh, mm, ss, rsv, nsec) = struct.unpack_from(INFO_FMT, d, 0)
    print("== %s  (size=%d)" % (os.path.basename(path), len(d)))
    print("  cksum=0x%08x ver=%d cbHeader=%d(0x%x) productID=0x%x hwVer=%r fwID=%d fwVer=0x%08x"
          % (cksum, ver, cbHeader, cbHeader, pid, chr(hwv), fwid, fwver))
    print("  product=%r firmware=%r build=%04d-%02d-%02d %02d:%02d:%02d nsec=%d"
          % (pname.split(b'\0')[0], fname.split(b'\0')[0], yr, mo, da, hh, mm, ss, nsec))
    off = INFO_LEN
    fcur = cbHeader   # payload stored sequentially after full header
    for i in range(nsec):
        name, cbOffset, cbSection, dwChk = struct.unpack_from(SEC_FMT, d, off)
        off += SEC_LEN
        nm = name.split(b'\0')[0].decode()
        print("  [%d] %-18s flashDst=0x%08x len=0x%08x(%d) chk=0x%08x fileOff=0x%x"
              % (i, nm, cbOffset, cbSection, cbSection, dwChk, fcur))
        if extract:
            seg = d[fcur:fcur+cbSection]
            on = os.path.join(outdir, os.path.basename(path) + ".%d.%s.bin"
                              % (i, nm.replace('.', '_')))
            open(on, "wb").write(seg)
            print("        -> %s  first16=%s" % (os.path.basename(on), seg[:16].hex()))
        fcur += cbSection
    print("  payload_end=0x%x filesize=0x%x" % (fcur, len(d)))

if __name__ == "__main__":
    outdir = sys.argv[1]
    os.makedirs(outdir, exist_ok=True)
    ex = "--extract" in sys.argv
    for p in sys.argv[2:]:
        if p == "--extract": continue
        parse(p, outdir, ex)
