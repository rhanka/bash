// GNU bc -l math library written in bc (clean-room from standard Taylor/Newton series).

export const BC_MATH_LIB = `
scale = 20
define e(x) {
  auto a, d, e, f, i, m, n, v, z
  a = scale; z = 0
  if (x < 0) { z = 1; x = -x }
  f = 1; scale = a + 10; m = 0
  while (x > 0.5) { x = x / 2; m = m + 1 }
  v = 1 + x; d = 1; e = x
  for (i = 2; 1; i++) {
    e = e * x; d = d * i; f = e / d
    if (f == 0) break
    v = v + f
  }
  for (i = 0; i < m; i++) v = v * v
  if (z) v = 1 / v
  scale = a; return v / 1
}
define l(x) {
  auto a, e, f, i, k, m, s, t, u, v
  a = scale; if (x <= 0) { print "ln of non-positive\\n"; return 0 }
  scale = a + 6; m = 0; v = x
  while (v >= 2) { v = sqrt(v); m = m + 1 }
  while (v < 0.5) { v = sqrt(v); m = m + 1 }
  t = (v - 1) / (v + 1); u = t * t; s = t; e = t
  for (i = 3; 1; i += 2) { e = e * u; f = e / i; if (f == 0) break; s = s + f }
  s = 2 * s; for (i = 0; i < m; i++) s = s * 2
  scale = a; return s / 1
}
define a(x) {
  auto a, f, i, m, n, s, t, u
  a = scale; n = 0; if (x < 0) { n = 1; x = -x }
  scale = a + 6; m = 0
  while (x > 0.2) { x = x / (1 + sqrt(1 + x * x)); m = m + 1 }
  u = -x * x; s = x; t = x
  for (i = 3; 1; i += 2) { t = t * u; f = t / i; if (f == 0) break; s = s + f }
  for (i = 0; i < m; i++) s = s * 2
  if (n) s = -s
  scale = a; return s / 1
}
define s(x) {
  auto a, f, i, m, n, p, q, s, t, u
  a = scale; scale = a + 6; p = 4 * a(1); n = 0
  if (x < 0) { n = 1; x = -x }
  q = 2 * p; scale = 0; m = x / q; scale = a + 6; x = x - m * q
  if (x > p) { x = x - p; n = 1 - n }
  if (x > p / 2) x = p - x
  u = -x * x; s = x; t = x
  for (i = 3; 1; i += 2) { t = t * u / (i * (i - 1)); if (t == 0) break; s = s + t }
  if (n) s = -s
  scale = a; return s / 1
}
define c(x) { auto a; a = scale; scale = a + 4; x = s(x + 2 * a(1)); scale = a; return x / 1 }
define j(n, x) {
  auto a, f, i, k, m, p, s, t, u
  a = scale; scale = 0; n = n / 1; scale = a + 6
  if (n < 0) { m = 1; n = -n }
  t = 1; for (i = 1; i <= n; i++) t = t * x / (2 * i)
  u = -x * x / 4; s = t
  for (i = 1; 1; i++) { t = t * u / (i * (i + n)); if (t == 0) break; s = s + t }
  if (m && n % 2 != 0) s = -s
  scale = a; return s / 1
}
`;
