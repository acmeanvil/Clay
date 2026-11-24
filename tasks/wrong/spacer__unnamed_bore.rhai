// fails: feature "bore"
// Right shape, but the bore isn't named.
difference(cylinder([0, 0], 6, 0, 10), hole([0, 0], 6.4, -1, 11))
