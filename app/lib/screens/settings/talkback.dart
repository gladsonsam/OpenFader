part of '../settings.dart';

/// The shell owns the gesture and its pending receipt. Disposing a surface only
/// cancels the captured press; it never restores an unrelated mixer value.
class _TalkbackSurface extends StatefulWidget {
  final SettingsStore store;
  final DestinationControlVm control;
  const _TalkbackSurface({
    super.key,
    required this.store,
    required this.control,
  });

  @override
  State<_TalkbackSurface> createState() => _TalkbackSurfaceState();
}

class _TalkbackSurfaceState extends State<_TalkbackSurface> {
  late final TalkbackGestureController _gesture = widget.store.talkbackGesture(
    widget.control,
  );
  final _focus = FocusNode();
  final _clock = Stopwatch()..start();
  int? _pointerStarted;
  LogicalKeyboardKey? _heldKey;
  String? _preferenceError;
  bool _savingMode = false;

  @override
  void dispose() {
    _gesture.cancel();
    _focus.dispose();
    super.dispose();
  }

  void _cancel() {
    _pointerStarted = null;
    _heldKey = null;
    _gesture.cancel();
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.escape) {
      _cancel();
      return KeyEventResult.handled;
    }
    if (key != LogicalKeyboardKey.space && key != LogicalKeyboardKey.enter) {
      return KeyEventResult.ignored;
    }
    if (event is KeyDownEvent && _heldKey == null && _gesture.canPress) {
      _heldKey = key;
      _gesture.press(widget.store.prefs.talkbackMode);
    } else if (event is KeyUpEvent && key == _heldKey) {
      _heldKey = null;
      _gesture.release();
    }
    return KeyEventResult.handled;
  }

  Future<void> _mode(TalkbackModePreference mode) async {
    _cancel();
    setState(() {
      _savingMode = true;
      _preferenceError = null;
    });
    try {
      await widget.store.setTalkbackMode(mode);
    } catch (error) {
      if (mounted) setState(() => _preferenceError = plainError(error));
    } finally {
      if (mounted) setState(() => _savingMode = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final mode = widget.store.prefs.talkbackMode;
    final control = widget.control;
    final enabled = !_savingMode && (_gesture.canPress || _gesture.held);
    final state = _gesture.busy
        ? 'Sending…'
        : control.authority == 'verified' && control.value == 1
        ? 'On'
        : control.authority == 'verified' && control.value == 0
        ? 'Off'
        : 'Unavailable';
    final hint = switch (mode) {
      TalkbackModePreference.momentary => 'Hold to talk; release to stop.',
      TalkbackModePreference.latch => 'Tap to toggle talkback.',
      TalkbackModePreference.auto => 'Tap to toggle, or hold to talk.',
    };
    final unavailable = _gesture.busy
        ? 'Waiting for the mixer.'
        : _savingMode
        ? 'Saving.'
        : 'Not available now.';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ConsoleSectionRow(
          children: [
            for (final choice in TalkbackModePreference.values)
              Expanded(
                child: Semantics(
                  selected: choice == mode,
                  hint: _savingMode ? unavailable : null,
                  child: ConsoleKey(
                    section: true,
                    label: switch (choice) {
                      TalkbackModePreference.momentary => 'Momentary',
                      TalkbackModePreference.latch => 'Latch',
                      TalkbackModePreference.auto => 'Auto',
                    },
                    on: choice == mode,
                    toggle: true,
                    onPressed: _savingMode ? null : () => _mode(choice),
                  ),
                ),
              ),
          ],
        ),
        ColoredBox(
          color: ConsolePalette.of(context).line,
          child: const SizedBox(height: 1),
        ),
        Padding(
          padding: AppDesign.panelPadding,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Focus(
                focusNode: _focus,
                onKeyEvent: _key,
                onFocusChange: (focused) {
                  if (!focused) _cancel();
                  if (mounted) setState(() {});
                },
                child: Semantics(
                  button: true,
                  enabled: enabled,
                  focusable: true,
                  focused: _focus.hasFocus,
                  label: control.destinationName,
                  value: state,
                  hint: enabled ? hint : unavailable,
                  onTap: enabled
                      ? () => _gesture.tap(widget.store.prefs.talkbackMode)
                      : null,
                  child: Listener(
                    onPointerDown: (_) {
                      _pointerStarted = _clock.elapsedMilliseconds;
                    },
                    onPointerCancel: (_) => _cancel(),
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTapDown: enabled
                          ? (_) {
                              _focus.requestFocus();
                              _gesture.press(
                                mode,
                                elapsedMilliseconds:
                                    _clock.elapsedMilliseconds -
                                    (_pointerStarted ??
                                        _clock.elapsedMilliseconds),
                              );
                            }
                          : null,
                      onTapUp: (_) {
                        _pointerStarted = null;
                        _gesture.release();
                      },
                      onTapCancel: _cancel,
                      child: ExcludeFocus(
                        child: ExcludeSemantics(
                          child: IgnorePointer(
                            child: DecoratedBox(
                              decoration: BoxDecoration(
                                border: _focus.hasFocus
                                    ? Border.all(
                                        color: ConsolePalette.of(context)
                                            .accent,
                                      )
                                    : null,
                              ),
                              child: ConstrainedBox(
                                constraints: const BoxConstraints(
                                  minWidth: AppDesign.touchTarget,
                                  minHeight: AppDesign.touchTarget,
                                ),
                                child: ConsoleButton(
                                  label: state == 'Off'
                                      ? switch (mode) {
                                          TalkbackModePreference.momentary =>
                                            'Hold to talk',
                                          TalkbackModePreference.latch =>
                                            'Tap to talk',
                                          TalkbackModePreference.auto =>
                                            'Tap or hold',
                                        }
                                      : state == 'On'
                                      ? 'Live'
                                      : state,
                                  icon: state == 'On'
                                      ? Icons.mic
                                      : Icons.mic_off_outlined,
                                  selected: state == 'On',
                                  size: ConsoleButtonSize.regular,
                                  onPressed: enabled ? () {} : null,
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
              ConsoleStatusLine(
                _gesture.error ??
                    (enabled || _gesture.busy ? null : unavailable),
                tone: ConsoleTextTone.muted,
                padding: const EdgeInsets.only(top: AppDesign.spaceXs),
              ),
              ConsoleFeedback(message: _preferenceError),
            ],
          ),
        ),
      ],
    );
  }
}
