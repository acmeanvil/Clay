// fails: feature "inlet"
// A teardrop whose pointed roof starts at the circle's centre, not where its sides touch
// the circle: the inlet comes out 11.3 mm wide, not 8 (Sonnet, sixth live run).
fn td(a, b) {
    // teardrop profile: a, b are offsets from the centre; round bottom, 45 degree roof
    let c = sqrt(a*a + b*b) - 4.0;
    let d = max(abs(a) + b - 5.657, -b);
    min(c, d)
}
let block = cuboid([0,0,0],[60,40,30]);
let main = max(td(y-20.0, z-15.0), max(-(x+1.0), x-45.0));
let l1 = max(td(x-15.0, z-15.0), max(-(y-10.0), y-20.0));
let l2 = max(td(x-45.0, z-15.0), max(-(y-20.0), y-30.0));
let o1 = feature("outlet_1", hole([15,10], 6, 15, 31));
let o2 = feature("outlet_2", hole([45,30], 6, 15, 31));
let inlet = feature("inlet", intersection(main, cuboid([-1,0,0],[1,40,30])));
difference(block, union(main, l1, l2, o1, o2))
