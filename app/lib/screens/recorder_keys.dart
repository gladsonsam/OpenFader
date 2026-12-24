import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../ui/console.dart';

enum RecorderAction {
  playPause,
  back,
  forward,
  start,
  end,
  zoomIn,
  zoomOut,
  zoomFit,
  follow,
  loop,
  trackUp,
  trackDown,
  mute,
  solo,
  marker,
  previousMarker,
  nextMarker,
  plugins,
  undo,
  redo,
}

/// The keys for the tracks of the recorder. They are asked before the controls
/// are: an arrow would go on to a control that starts or stops something.
class RecorderKeys {
  /// Whether the page is the one that is used now.
  final bool Function() allowed;

  /// [fine] while Shift is held.
  final void Function(RecorderAction action, {required bool fine}) onAction;
  RecorderKeys({required this.allowed, required this.onAction}) {
    FocusManager.instance.addEarlyKeyEventHandler(_key);
  }

  void dispose() => FocusManager.instance.removeEarlyKeyEventHandler(_key);

  static final _actions = {
    LogicalKeyboardKey.space: RecorderAction.playPause,
    LogicalKeyboardKey.arrowLeft: RecorderAction.back,
    LogicalKeyboardKey.arrowRight: RecorderAction.forward,
    LogicalKeyboardKey.home: RecorderAction.start,
    LogicalKeyboardKey.end: RecorderAction.end,
    LogicalKeyboardKey.add: RecorderAction.zoomIn,
    LogicalKeyboardKey.equal: RecorderAction.zoomIn,
    LogicalKeyboardKey.numpadAdd: RecorderAction.zoomIn,
    LogicalKeyboardKey.minus: RecorderAction.zoomOut,
    LogicalKeyboardKey.numpadSubtract: RecorderAction.zoomOut,
    LogicalKeyboardKey.keyZ: RecorderAction.zoomFit,
    LogicalKeyboardKey.keyF: RecorderAction.follow,
    LogicalKeyboardKey.keyL: RecorderAction.loop,
    LogicalKeyboardKey.arrowUp: RecorderAction.trackUp,
    LogicalKeyboardKey.arrowDown: RecorderAction.trackDown,
    LogicalKeyboardKey.keyM: RecorderAction.mute,
    LogicalKeyboardKey.keyS: RecorderAction.solo,
    LogicalKeyboardKey.keyK: RecorderAction.marker,
    LogicalKeyboardKey.keyP: RecorderAction.plugins,
  };

  /// By what they type: many keyboards have them on other keys, with AltGr.
  static const _typed = {
    '[': RecorderAction.previousMarker,
    ']': RecorderAction.nextMarker,
  };

  /// A control that has the keyboard uses these itself.
  static const _shared = {
    RecorderAction.playPause,
    RecorderAction.back,
    RecorderAction.forward,
    RecorderAction.start,
    RecorderAction.end,
    RecorderAction.trackUp,
    RecorderAction.trackDown,
  };

  /// Go on while the key is held.
  static const _steps = {
    RecorderAction.back,
    RecorderAction.forward,
    RecorderAction.zoomIn,
    RecorderAction.zoomOut,
    RecorderAction.trackUp,
    RecorderAction.trackDown,
  };

  /// The arrows take finer steps with Shift, and many keyboards need it for +.
  static const _shifted = {
    RecorderAction.back,
    RecorderAction.forward,
    RecorderAction.zoomIn,
  };

  /// The key that went down here and is still held.
  LogicalKeyboardKey? _held;
  final _sinceStep = Stopwatch()..start();

  /// The control that Space or Enter pressed last. When it goes off meanwhile,
  /// the keyboard moves to another control by itself, which must not be
  /// pressed next.
  FocusNode? _pressed;

  /// The control that the keyboard went to, with the line around it.
  static FocusNode? get _control {
    final node = FocusManager.instance.primaryFocus;
    return !ConsoleFocusRing.shown ||
            node == null ||
            node is FocusScopeNode ||
            node.skipTraversal
        ? null
        : node;
  }

  KeyEventResult _key(KeyEvent event) {
    if (event is KeyUpEvent) {
      if (event.logicalKey == _held) _held = null;
      return KeyEventResult.ignored;
    }
    final again = event is KeyRepeatEvent;
    if (!again) {
      _held = null;
      if (!ConsoleFocus.taps(event)) _pressed = null;
    }
    final keyboard = HardwareKeyboard.instance;
    final typed = _typed[event.character];
    final fine = keyboard.isShiftPressed;
    final undo =
        event.logicalKey == LogicalKeyboardKey.keyZ &&
        (keyboard.isControlPressed || keyboard.isMetaPressed) &&
        !keyboard.isAltPressed;
    final action = undo
        ? (fine ? RecorderAction.redo : RecorderAction.undo)
        : typed ?? _actions[event.logicalKey];
    if (event.synthesized ||
        !undo &&
            (typed == null &&
                    (keyboard.isControlPressed || keyboard.isAltPressed) ||
                keyboard.isMetaPressed) ||
        ConsoleFocus.isUsed(event) ||
        ConsoleFocus.typing ||
        !allowed()) {
      _held = null;
      return KeyEventResult.ignored;
    }
    if (again) {
      if (action == null || event.logicalKey != _held) {
        return KeyEventResult.ignored;
      }
      if (_steps.contains(action) &&
          _sinceStep.elapsed >= ConsoleFocusRing.pace) {
        _sinceStep.reset();
        onAction(action, fine: fine);
      }
      return KeyEventResult.handled;
    }
    final control = _control;
    final moved = _pressed != null && !identical(_pressed, control);
    if (ConsoleFocus.taps(event) && !moved) _pressed = control;
    if (action == null ||
        fine && !undo && typed == null && !_shifted.contains(action) ||
        control != null && _shared.contains(action) && !moved) {
      return KeyEventResult.ignored;
    }
    _held = event.logicalKey;
    _sinceStep.reset();
    onAction(action, fine: fine);
    // Also when there was nothing to do.
    return KeyEventResult.handled;
  }
}
