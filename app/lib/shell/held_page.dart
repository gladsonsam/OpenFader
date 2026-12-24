/// The page that was open when the connection to the mixer was lost. It stays
/// where it is, as a picture, until the mixer has been read again.
library;

import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../engine.dart';
import '../mixer/design.dart';
import '../ui/console.dart';

/// What was drawn last, and how large.
typedef HeldPart = ({ui.Image image, Size size});

class _Held {
  final Object place;
  final Size window;
  final HeldPart page;

  /// The menu of the page, where it is under the toolbar at the side.
  final HeldPart? menu;
  final String driver, host, model;
  final List<(AxisDirection, double)> scrolls;
  const _Held({
    required this.place,
    required this.window,
    required this.page,
    required this.menu,
    required this.driver,
    required this.host,
    required this.model,
    required this.scrolls,
  });
}

class PageHold {
  /// A mixer that is back but takes longer to read than this shows its page
  /// with what there is.
  static const _readLimit = Duration(seconds: 6);

  final _page = GlobalKey(), _menu = GlobalKey();
  final _wait = Stopwatch();
  _Held? _held;
  bool _leaving = false;

  /// Around the live page, so that it can be held.
  Widget page(Widget child) => _HeldBoundary(key: _page, child: child);
  Widget menu(Widget child) => _HeldBoundary(key: _menu, child: child);

  /// The menu that belongs to the page of [place].
  HeldPart? menuOf(BuildContext context, Object place) =>
      has(context, place) ? _held?.menu : null;

  /// Whether there is a picture of [place] that fits the window as it is now.
  bool has(BuildContext context, Object place) =>
      _held?.place == place && _held?.window == MediaQuery.sizeOf(context);

  /// Whether there is a picture of [place], whatever the window is now.
  bool holds(Object place) => _held?.place == place;

  /// The place that is kept.
  Object? get place => _held?.place;

  /// The mixer is back, but the page would still be half empty.
  bool waits(EngineState engine, Object place) =>
      _held?.place == place &&
      !_leaving &&
      engine.connected &&
      engine.loadProgress?.finished != true &&
      _wait.elapsed < _readLimit;

  /// Waits for one more frame, in which the meters are empty, and keeps it.
  /// Called before the engine drops its values.
  Future<void> take(Object? place, EngineState engine) async {
    final context = _page.currentContext;
    if (place == null || context == null || engine.driver == 'sim') return;
    final scheduler = SchedulerBinding.instance;
    if (scheduler.framesEnabled) {
      await scheduler.endOfFrame.timeout(
        const Duration(milliseconds: 100),
        onTimeout: () {},
      );
    }
    if (!context.mounted) return;
    final ratio = MediaQuery.devicePixelRatioOf(context);
    final page = _HeldBoundary.draw(_page, ratio);
    if (page == null) return;
    _drop();
    _wait
      ..stop()
      ..reset();
    _held = _Held(
      place: place,
      window: MediaQuery.sizeOf(context),
      page: page,
      menu: _HeldBoundary.draw(_menu, ratio),
      driver: engine.driver,
      host: engine.linkIp,
      model: engine.model,
      scrolls: [
        for (final position in _scrolls(context))
          (position.axisDirection, position.pixels),
      ],
    );
  }

  /// Called after each poll. [live] when the page of [place] can be shown
  /// again, [gone] when it is not to come back. With [hostLost] the values in
  /// [engine] are old. True when something changed.
  bool follow(
    EngineState engine, {
    required bool Function(Object place) live,
    required bool gone,
    required bool hostLost,
    required VoidCallback changed,
  }) {
    final held = _held;
    if (held == null || _leaving) return false;
    final other =
        engine.connected &&
        (engine.driver != held.driver ||
            engine.linkIp.isNotEmpty && engine.linkIp != held.host ||
            engine.model.isNotEmpty && engine.model != held.model);
    if (gone || other) {
      _drop();
      return true;
    }
    if (hostLost || !engine.connected || engine.mixerSilent) {
      _wait
        ..stop()
        ..reset();
    } else {
      _wait.start();
    }
    if (!live(held.place)) return false;
    // The live page is laid out and scrolled under the picture first.
    _leaving = true;
    unawaited(_leave(held, changed));
    return true;
  }

  Future<void> _leave(_Held held, VoidCallback changed) async {
    final scheduler = SchedulerBinding.instance;
    if (scheduler.framesEnabled) {
      await scheduler.endOfFrame;
      _scrollBack(held);
      await scheduler.endOfFrame;
    }
    if (_held != held) return;
    _drop();
    changed();
  }

  void _scrollBack(_Held held) {
    final context = _page.currentContext;
    if (_held != held || context == null || !context.mounted) return;
    final now = _scrolls(context).toList();
    if (now.length != held.scrolls.length) return;
    for (final (i, position) in now.indexed) {
      final (direction, pixels) = held.scrolls[i];
      if (position.axisDirection != direction ||
          !position.hasContentDimensions) {
        continue;
      }
      final to = pixels.clamp(
        position.minScrollExtent,
        position.maxScrollExtent,
      );
      if ((to - position.pixels).abs() > .5) position.jumpTo(to);
    }
  }

  static Iterable<ScrollPosition> _scrolls(BuildContext context) {
    final found = <ScrollPosition>[];
    void look(Element element) {
      if (element case StatefulElement(:final ScrollableState state)
          when state.position.hasPixels) {
        found.add(state.position);
      }
      element.visitChildren(look);
    }

    context.visitChildElements(look);
    return found;
  }

  void _drop() {
    final held = _held;
    _held = null;
    _leaving = false;
    if (held == null) return;
    // It may still be on the screen in this frame.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      held.page.image.dispose();
      held.menu?.image.dispose();
    });
  }

  void dispose() => _drop();

  /// The page of [place]: live, held, or for a moment the one over the other.
  Widget over(
    BuildContext context,
    Object place, {
    required String name,
    required bool waiting,
    required Widget Function() child,
    Alignment alignment = Alignment.topLeft,
  }) {
    final held = has(context, place) ? _held : null;
    return Stack(
      fit: StackFit.passthrough,
      children: [
        if (held == null || !waiting) page(child()),
        if (held != null)
          Positioned.fill(
            key: const ValueKey('held'),
            child: HeldPicture(held.page, name: name, alignment: alignment),
          ),
      ],
    );
  }
}

/// Dimmed, and not to be touched.
class HeldPicture extends StatelessWidget {
  final HeldPart part;
  final String name;

  /// Where the picture stays when a toolbar has a part of its place.
  final Alignment alignment;
  const HeldPicture(
    this.part, {
    super.key,
    this.name = '',
    this.alignment = Alignment.topLeft,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    label: name.isEmpty ? null : '$name, last values',
    child: AbsorbPointer(
      child: ClipRect(
        child: OverflowBox(
          alignment: alignment,
          minWidth: part.size.width,
          maxWidth: part.size.width,
          minHeight: part.size.height,
          maxHeight: part.size.height,
          child: DecoratedBox(
            position: DecorationPosition.foreground,
            decoration: BoxDecoration(
              color: ConsolePalette.of(context).background
                  .withValues(alpha: 1 - AppDesign.lastKnownOpacity),
            ),
            child: RawImage(image: part.image, fit: BoxFit.fill),
          ),
        ),
      ),
    ),
  );
}

class _HeldBoundary extends SingleChildRenderObjectWidget {
  const _HeldBoundary({super.key, required Widget super.child});

  @override
  _RenderHeldBoundary createRenderObject(BuildContext context) =>
      _RenderHeldBoundary();

  /// What [key] has on the screen, even if it is about to change.
  static HeldPart? draw(GlobalKey key, double ratio) {
    final box = key.currentContext?.findRenderObject();
    return box is _RenderHeldBoundary && box.attached ? box.draw(ratio) : null;
  }
}

class _RenderHeldBoundary extends RenderRepaintBoundary {
  HeldPart? draw(double ratio) {
    final drawn = layer;
    if (drawn is! OffsetLayer || !hasSize || size.isEmpty) return null;
    return (
      image: drawn.toImageSync(Offset.zero & size, pixelRatio: ratio),
      size: size,
    );
  }
}

/// In the place of the notices for as long as the mixer is away.
class LinkLostBar extends StatelessWidget {
  /// Nobody looks for the mixer any more.
  final bool stopped;

  /// The mixer is there, and what the page shows is being read again.
  final bool reading;

  /// Null where this device cannot connect the mixer itself.
  final VoidCallback? onReconnect;
  final VoidCallback? onConnections;

  /// For someone who has no Connections. The only key then, also while
  /// something still looks for the mixer.
  final VoidCallback? onTryAgain;

  /// The computer has ended the sign-in of this browser. The only key then.
  final VoidCallback? onSignIn;
  const LinkLostBar({
    super.key,
    required this.stopped,
    this.onReconnect,
    this.onConnections,
    this.onTryAgain,
    this.onSignIn,
  }) : reading = false;

  const LinkLostBar.reading({super.key})
    : stopped = false,
      reading = true,
      onReconnect = null,
      onConnections = null,
      onTryAgain = null,
      onSignIn = null;

  String get text => reading
      ? 'Reading the mixer…'
      : onSignIn != null
      ? 'Signed out'
      : stopped
      ? 'Mixer disconnected'
      : 'Reconnecting…';

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final again = stopped ? onReconnect : null;
    final onPressed = onSignIn ?? onTryAgain ?? again ?? onConnections;
    Widget words(TextAlign align) => Semantics(
      liveRegion: true,
      label: text,
      excludeSemantics: true,
      child: Align(
        alignment: align == TextAlign.center
            ? Alignment.center
            : Alignment.centerLeft,
        child: ConsoleFitText(
          [text],
          wrap: true,
          textAlign: align,
          style: mixerType(
            context,
            AppDesign.body,
            weight: FontWeight.w600,
            color: p.amber,
          ),
        ),
      ),
    );
    final key = ConsoleButton(
      label: onSignIn != null
          ? 'Sign in'
          : onTryAgain != null
          ? 'Try again'
          : again == null
          ? 'Connections'
          : 'Reconnect',
      size: ConsoleButtonSize.compact,
      onPressed: onPressed,
    );
    return Material(
      color: p.panel,
      child: LayoutBuilder(
        builder: (context, box) =>
            // In the sidebar of a phone on its side.
            box.maxWidth < AppDesign.touchTarget * 5 &&
                box.maxHeight >= AppDesign.touchTarget * 1.8
            ? Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceSm,
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Expanded(child: words(TextAlign.center)),
                    if (onPressed != null) key,
                  ],
                ),
              )
            : Padding(
                padding: const EdgeInsets.only(
                  left: AppDesign.spaceMd,
                  right: AppDesign.spaceXs,
                ),
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    Expanded(child: words(TextAlign.start)),
                    if (onPressed != null) key,
                  ],
                ),
              ),
      ),
    );
  }
}
