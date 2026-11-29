# Changelog

## 0.26

- Animation timer runs at 12 ms instead of 8 ms, which lowers CPU load while
  scrolling.
- Classic uses a finite cubic ease-out tail. It keeps the starting slope of the
  old curve, reaches the target instead of decaying forever, and carries
  rounding remainders between events.
- Removed the old exponential Classic implementation.
- Settings format and single-instance lock are unchanged.
