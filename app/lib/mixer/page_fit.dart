import 'dart:math' as math;
import 'dart:ui' show Size;

import '../design.dart';
import 'page_layout.dart';

/// The sizes a page built from pieces can be arranged for.
enum PageSize {
  computer('Tablet and computer'),
  phone('Phone'),
  side('Phone on its side');

  final String label;
  const PageSize(this.label);

  static PageSize _plain(Size window) => AppDesign.landscapePhone(window)
      ? side
      : window.width < AppDesign.phoneBreakpoint
      ? phone
      : computer;

  /// The size of [window]. From [now] it changes only a little way past the
  /// limit, so a window that rests on it does not go back and forth.
  static PageSize of(Size window, [PageSize? now]) {
    const past = AppDesign.spaceXl;
    final plain = _plain(window);
    if (now == null || plain == now) return plain;
    for (final dx in const [-past, 0.0, past]) {
      for (final dy in const [-past, 0.0, past]) {
        if (_plain(Size(window.width + dx, window.height + dy)) == now) {
          return now;
        }
      }
    }
    return plain;
  }
}

/// What a page has to fit: the size, and the rows of the grid that a touch
/// target, a fader and a whole strip need at least.
class PageFit {
  /// A fader piece with its name, and what the mute of a strip adds.
  static const _fader = 240.0;

  final PageSize size;
  final int touch, fader, strip;

  /// How much larger than usual everything is.
  final double larger;
  const PageFit._(this.size, this.touch, this.fader, this.strip, this.larger);

  /// [height] is what the page has in the window, and [target] the smallest
  /// control to touch. Larger text and targets make the pieces higher.
  factory PageFit(
    PageSize size, {
    required double height,
    required double target,
    required double text,
  }) {
    return PageFit._of(
      size,
      height,
      math.max(1.0, target / AppDesign.touchTarget) * text.clamp(1.0, 2.0),
    );
  }

  /// A usual window of [size], to arrange a page for it on another one.
  PageFit on(PageSize size) => size == this.size
      ? this
      : PageFit._of(size, screenOf(size).height, larger);

  /// One screen of a page on a usual window of [size].
  static Size screenOf(PageSize size) => switch (size) {
    PageSize.computer => const Size(357, 724),
    PageSize.phone => const Size(320, 792),
    PageSize.side => const Size(333, 384),
  };

  /// How many screens are beside each other there.
  static int across(PageSize size) => switch (size) {
    PageSize.computer => 3,
    PageSize.phone => 1,
    PageSize.side => 2,
  };

  factory PageFit._of(PageSize size, double height, double larger) {
    final row = math.max(1.0, height) / PageLayout.rows;
    // A piece that is higher than the window alone is as high as the window.
    int rows(double least) => (least / row).ceil().clamp(1, PageLayout.rows);
    return PageFit._(
      size,
      rows(AppDesign.touchTarget * larger),
      rows(_fader * larger),
      rows((_fader + AppDesign.touchTarget) * larger),
      larger,
    );
  }

  static bool _isFader(PieceKind kind) => switch (kind) {
    PieceKind.level ||
    PieceKind.fader ||
    PieceKind.group ||
    PieceKind.strip => true,
    _ => false,
  };

  int least(PieceKind kind) => kind == PieceKind.strip
      ? strip
      : _isFader(kind)
      ? fader
      : touch;

  /// What [page] shows here: as someone arranged it, else by itself.
  PageLayout show(PageLayout page) => switch (page.sizes[size]) {
    final tiles? => PageLayout(tiles, main: page.main),
    null => arrange(page),
  };

  /// [page] as it is arranged where nobody arranged it by hand. The page is
  /// made on a wide window. On a phone a screen stays as it is while each of
  /// its pieces is high enough. Else they go to screens of their own in the
  /// order they are read, faders at full height. Every piece keeps its place
  /// in the list.
  PageLayout arrange(PageLayout page) {
    if (size == PageSize.computer || size == page.madeOn) return page;
    final next = <PagePiece?>[...page.tiles];
    var moved = 0, any = false;
    for (var screen = 0; screen < page.screens; screen++) {
      final here = [
        for (final (index, tile) in page.tiles.indexed)
          if (tile.screen == screen) (index, tile),
      ];
      final first = screen + moved;
      if (here.every((piece) => piece.$2.height >= least(piece.$2.control))) {
        for (final (index, tile) in here) {
          next[index] = tile.place(screen: first);
        }
        continue;
      }
      any = true;
      here.sort((a, b) => a.$2.y != b.$2.y ? a.$2.y - b.$2.y : a.$2.x - b.$2.x);
      // Only the pieces of this screen, on screens counted from it.
      var own = PageLayout(const []);
      for (final (index, tile) in here) {
        final height = _isFader(tile.control)
            ? PageLayout.rows
            : math.max(tile.height, least(tile.control));
        final at = own.free(tile.place(screen: 0, x: 0, y: 0, height: height));
        if (at == null || first + at.screen >= PageLayout.maxScreens) {
          return page;
        }
        own = own.withTiles([...own.tiles, at]);
        next[index] = at.place(screen: first + at.screen);
      }
      moved += own.screens - 1;
    }
    // A page that is full to the last screen stays as it was made.
    return !any || page.screens + moved > PageLayout.maxScreens
        ? page
        : PageLayout(next.nonNulls, main: page.main);
  }

  @override
  bool operator ==(Object other) =>
      other is PageFit &&
      other.size == size &&
      other.larger == larger &&
      other.touch == touch &&
      other.fader == fader &&
      other.strip == strip;

  @override
  int get hashCode => Object.hash(size, touch, fader, strip, larger);
}
