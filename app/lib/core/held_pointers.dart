import 'package:flutter/gestures.dart';

/// The fingers and buttons that are down, so that they can be let go when the
/// app leaves the screen. The system does not always say so itself, and what
/// was held would then still be held when the app shows again.
class HeldPointers {
  HeldPointers() {
    GestureBinding.instance.pointerRouter.addGlobalRoute(_seen);
  }

  final _clock = Stopwatch()..start();
  final _held = <int, ({PointerEvent event, Duration at})>{};

  void _seen(PointerEvent event) {
    if (event is PointerUpEvent || event is PointerCancelEvent) {
      _held.remove(event.pointer);
    } else if (event is PointerDownEvent || _held.containsKey(event.pointer)) {
      _held[event.pointer] = (event: event, at: _clock.elapsed);
    }
  }

  bool get any => _held.isNotEmpty;

  /// Ends each gesture as if the system had taken it. What the system reports
  /// about these pointers later goes nowhere.
  void release() {
    for (final (:event, :at) in _held.values.toList()) {
      GestureBinding.instance.handlePointerEvent(
        PointerCancelEvent(
          viewId: event.viewId,
          // How long it was held decides whether a value goes back.
          timeStamp: event.timeStamp + (_clock.elapsed - at),
          pointer: event.pointer,
          kind: event.kind,
          device: event.device,
          position: event.position,
          embedderId: event.embedderId,
        ),
      );
    }
    _held.clear();
  }

  void dispose() =>
      GestureBinding.instance.pointerRouter.removeGlobalRoute(_seen);
}
