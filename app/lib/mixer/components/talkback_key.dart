import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/talkback_gesture.dart';
import '../../settings/prefs.dart';
import '../../ui/console.dart';

/// The talkback of the mixer. [changes] tells when it is switched.
typedef Talkback = ({
  TalkbackGestureController gesture,
  bool Function() on,
  Listenable changes,
});

/// Talks while it is held or from tap to tap, as chosen on the monitor page.
class TalkbackKey extends StatefulWidget {
  final Talkback talkback;
  final Widget Function(BuildContext context, bool on) builder;

  /// Instead of the mode from the preferences.
  final TalkbackModePreference? mode;
  final String name;
  const TalkbackKey({
    super.key,
    required this.talkback,
    this.mode,
    this.name = 'Talkback',
    required this.builder,
  });

  @override
  State<TalkbackKey> createState() => _TalkbackKeyState();
}

class _TalkbackKeyState extends State<TalkbackKey> {
  static const _holdDelay = Duration(milliseconds: 80);

  bool _held = false;
  String? _error;

  TalkbackGestureController get _gesture => widget.talkback.gesture;
  TalkbackModePreference get _mode =>
      widget.mode ?? PrefsService.instance.talkbackMode;

  @override
  void initState() {
    super.initState();
    _error = _gesture.error;
    widget.talkback.changes.addListener(_changed);
  }

  @override
  void didUpdateWidget(TalkbackKey old) {
    super.didUpdateWidget(old);
    if (old.talkback.changes != widget.talkback.changes) {
      old.talkback.changes.removeListener(_changed);
      widget.talkback.changes.addListener(_changed);
    }
    if (old.talkback.gesture != _gesture && _held) {
      _held = false;
      old.talkback.gesture.cancel();
    }
  }

  @override
  void dispose() {
    widget.talkback.changes.removeListener(_changed);
    if (_held) _gesture.cancel();
    super.dispose();
  }

  void _changed() {
    if (!mounted) return;
    final error = _gesture.error;
    if (error != null && error != _error) _say(error);
    _error = error;
    setState(() {});
  }

  void _say(String message) => showConsoleNotice(
    context,
    ConsoleNotice(message, icon: Icons.mic_off_outlined, problem: true),
  );

  bool get _ready {
    if (_gesture.takesPress) return true;
    if (!_gesture.busy) _say('Talkback is not available now.');
    return false;
  }

  void _tap() {
    if (_mode == TalkbackModePreference.momentary) {
      showConsoleNotice(
        context,
        const ConsoleNotice('Hold to talk.', icon: Icons.mic_none),
      );
    } else if (_ready) {
      _gesture.tap(_mode);
    }
  }

  void _press() {
    if (!_ready) return;
    _held = true;
    _gesture.press(_mode, elapsedMilliseconds: _holdDelay.inMilliseconds);
  }

  void _release() {
    if (!_held) return;
    _held = false;
    _gesture.release();
  }

  void _cancel() {
    if (!_held) return;
    _held = false;
    _gesture.cancel();
  }

  @override
  Widget build(BuildContext context) {
    final on = widget.talkback.on();
    return Semantics(
      button: true,
      toggled: on,
      label: widget.name,
      onTap: () {
        if (_ready) _gesture.tap(_mode);
      },
      excludeSemantics: true,
      child: Tooltip(
        message: widget.name,
        triggerMode: TooltipTriggerMode.manual,
        child: ConsoleFocus(
          onTap: _tap,
          onPress: _mode == TalkbackModePreference.momentary ? _press : null,
          onRelease: _release,
          child: RawGestureDetector(
            behavior: HitTestBehavior.opaque,
            excludeFromSemantics: true,
            gestures: {
              TapGestureRecognizer:
                  GestureRecognizerFactoryWithHandlers<TapGestureRecognizer>(
                    TapGestureRecognizer.new,
                    (recognizer) => recognizer.onTap = _tap,
                  ),
              // Long enough to tell it from a scroll. It then stays held however
              // the finger moves.
              LongPressGestureRecognizer:
                  GestureRecognizerFactoryWithHandlers<
                    LongPressGestureRecognizer
                  >(
                    () => LongPressGestureRecognizer(duration: _holdDelay),
                    (recognizer) => recognizer
                      ..onLongPress = _press
                      ..onLongPressUp = _release
                      ..onLongPressCancel = _cancel,
                  ),
            },
            child: IgnorePointer(child: widget.builder(context, on)),
          ),
        ),
      ),
    );
  }
}
