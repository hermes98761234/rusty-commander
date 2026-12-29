import ctypes as c, datetime
px = c.CDLL('libpx.so.0'); libc = c.CDLL('libc.so.6')
libc.malloc.restype = c.c_void_p; libc.strdup.restype = c.c_void_p
class Field(c.Structure): _fields_=[('name',c.c_void_p),('type',c.c_char),('len',c.c_int),('dc',c.c_int)]
px.PX_new.restype = c.c_void_p
def make(path, spec, rows):
    doc = c.c_void_p(px.PX_new())
    arr = c.cast(libc.malloc(c.sizeof(Field)*len(spec)), c.POINTER(Field))
    for i,(n,t,l) in enumerate(spec):
        arr[i] = Field(libc.strdup(n.encode()), bytes([t]), l, 0)
    px.PX_create_file.argtypes=[c.c_void_p,c.POINTER(Field),c.c_int,c.c_char_p,c.c_int]
    assert px.PX_create_file(doc, arr, len(spec), path.encode(), 2) == 0
    size = sum(l for _,_,l in spec)
    for row in rows:
        buf = c.create_string_buffer(size); off = 0
        for (n,t,l),v in zip(spec,row):
            p = c.c_void_p(c.addressof(buf)+off); off += l
            if v is None: continue
            if t==1: px.PX_put_data_alpha(doc,p,l,c.c_char_p(v.encode()))
            elif t in (2,4,0x14,0x16): px.PX_put_data_long(doc,p,l,c.c_int(v))
            elif t==3: px.PX_put_data_short(doc,p,l,c.c_short(v))
            elif t in (5,6,0x15): px.PX_put_data_double(doc,p,l,c.c_double(v))
            elif t==9: px.PX_put_data_byte(doc,p,l,c.c_char(v))
        px.PX_put_record.argtypes=[c.c_void_p,c.c_char_p]
        px.PX_put_record(doc, buf.raw)
    px.PX_close(doc)
day = lambda y,m,d: datetime.date(y,m,d).toordinal()
spec=[('Name',1,12),('Qty',3,2),('Total',4,4),('Price',6,8),('Cost',5,8),('Ok',9,1),('Day',2,4),('At',0x14,4)]
rows=[['Keyboard',14,70000,24.5,-3.25,1,day(2026,12,29),(13*3600+5*60+9)*1000],
      ['Monitor',-6,-1,-189.0,1000000.0,0,day(1999,1,1),0],
      [None]*8]
make('/out/sample.db', spec, rows)
# many records, to span several data blocks
make('/out/many.db', [('Id',4,4),('Text',1,40)], [[i,'row %d'%i] for i in range(1,501)])
