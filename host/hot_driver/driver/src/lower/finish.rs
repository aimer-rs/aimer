//! Makes a [`Func`] of what was lowered.
use super::*;

impl L<'_> {
    pub(super) fn finish(self, name: String, ret: u32, args: Vec<(u32, u32)>) -> Func {
        let mut l = self;
        neat::neat(neat::Function {
            ins: &mut l.ins,
            pool: &mut l.pool,
            pads: &mut l.pads,
            lines: &mut l.lines,
            frame: l.max.next_multiple_of(16),
            ret,
            parts: std::mem::take(&mut l.parts),
        });
        let mut bytes = vec![];
        l.ins.w(&mut bytes);
        l.pool.w(&mut bytes);
        // Without the lines of the source, so that adding one does not change every function below it.
        for (i, r) in l.refs.iter().enumerate() {
            if !l.places.contains(&(i as u32)) {
                r.w(&mut bytes)
            }
        }
        args.w(&mut bytes);
        let uses: Vec<_> = l.uses.into_iter().collect();
        uses.w(&mut bytes);
        l.pads.w(&mut bytes);
        l.max.w(&mut bytes);
        ret.w(&mut bytes);
        let h = fnv(FNV, &bytes) | 1;
        bytes.clear();
        for i in &l.places {
            l.refs[*i as usize].w(&mut bytes)
        }
        l.lines.w(&mut bytes);
        let places = fnv(FNV, &bytes);
        Func {
            name,
            hash: h,
            frame: l.max.next_multiple_of(16),
            ret,
            args,
            ins: l.ins,
            pool: l.pool,
            refs: l.refs,
            uses,
            pads: l.pads,
            lines: l.lines,
            places,
            library: false,
        }
    }
}
