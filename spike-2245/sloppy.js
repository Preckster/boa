(function () { function sloppy(a) { var t = a + 1; return t; }
function run(n) { let s = 1; for (let i = 0; i < n; i++) s = (s + sloppy(i)) & 65535; return s; }
console.log(run(1000000)); })();
