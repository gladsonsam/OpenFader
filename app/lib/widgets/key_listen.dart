import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../core/destination_controls.dart';
import '../ui/console.dart';

/// Tap to latch or hold to audition. A release can arrive before the mixer
/// answers ON. Keep that intent with this exact activation across disposal.
class KeyListenButton extends StatefulWidget {
  final KeyListenStore store;
  final DestinationControlVm control;
  KeyListenButton({required this.store, required this.control})
    : super(
        key: ValueKey((
          store,
          control.epoch,
          control.generation,
          control.target,
          control.id,
        )),
      );

  @override
  State<KeyListenButton> createState() => _KeyListenButtonState();
}

class _KeyListenButtonState extends State<KeyListenButton>
    with WidgetsBindingObserver {
  late final KeyListenStore _store = widget.store;
  DestinationControlVm? _owned;
  bool _busy = false;
  bool _wanted = false;
  bool _held = false;
  bool _closed = false;
  bool _failed = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didUpdateWidget(KeyListenButton oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (_owned != null && widget.control != _owned && !_busy) {
      _owned = null;
      _wanted = false;
    }
    // It went off, so what comes on after this is not ours.
    if (!_busy && oldWidget.control.value == 1 && widget.control.value == 0) {
      _failed = false;
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed) _stop();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _closed = true;
    _stop();
    super.dispose();
  }

  void _changed() {
    if (!_closed && mounted) setState(() {});
  }

  Future<void> _start() async {
    final row = widget.control;
    if (_busy ||
        _closed ||
        row.value != 0 ||
        !_store.destinationControlIsCurrent(row)) {
      return;
    }
    _wanted = true;
    _busy = true;
    _failed = false;
    _changed();
    final result = await _store.setDestinationControlWithReceipt(row, 1);
    _busy = false;
    final receipt = result.applied;
    if (result.error == null &&
        receipt != null &&
        receipt.value == 1 &&
        receipt.keyListen &&
        receipt.epoch == row.epoch &&
        receipt.generation == row.generation &&
        receipt.target == row.target &&
        receipt.id == row.id &&
        receipt.revision != row.revision &&
        _store.destinationControlIsCurrent(receipt)) {
      _owned = receipt;
      if (!_wanted || _closed) {
        _stop();
        return;
      }
    } else {
      _wanted = false;
      _failed = true;
      _follow(row);
    }
    _changed();
  }

  /// It can still be on, also after this is closed.
  void _follow(DestinationControlVm row) =>
      _store.followSwitch(row, again: () => !_closed && (_busy || _owned != null));

  void _stop() {
    _held = false;
    _wanted = false;
    if (_busy) return;
    final row = _owned;
    if (row == null) return;
    _owned = null;
    if (!_store.destinationControlIsCurrent(row)) {
      _follow(row);
      _changed();
      return;
    }
    _busy = true;
    _changed();
    unawaited(
      _store.setDestinationControlWithReceipt(row, 0).then((result) {
        _busy = false;
        _failed = result.error != null;
        if (_failed) _follow(row);
        if (_failed && _store.destinationControlIsCurrent(row)) _owned = row;
        _changed();
      }),
    );
  }

  @override
  Widget build(BuildContext context) {
    final row = widget.control;
    final active = row.value == 1;
    final canTap =
        !_busy &&
        (!active || row == _owned || _failed) &&
        _store.destinationControlIsCurrent(row);
    final palette = ConsolePalette.of(context);
    final hint = _failed
        ? active
              ? 'Turn key listen off'
              : 'Check key listen on the mixer'
        : active && row != _owned && !_busy
        ? 'Listening on another device'
        : !canTap && !_busy
        ? 'Key listen'
        : 'Listen to ${row.label.toLowerCase()}';
    void toggle() {
      if (!active) return unawaited(_start());
      // The answer to the last change was lost, so this can be ours.
      if (_failed) _owned = row;
      _stop();
    }

    return Semantics(
      button: true,
      label: hint,
      enabled: canTap,
      toggled: active,
      onTap: canTap ? toggle : null,
      child: Listener(
        onPointerCancel: (_) {
          if (_held) _stop();
        },
        child: ConsoleFocus(
          onTap: canTap ? toggle : null,
          child: GestureDetector(
            excludeFromSemantics: true,
            behavior: HitTestBehavior.opaque,
            onTap: canTap ? toggle : null,
            onLongPressStart: (_) {
              if (canTap && !active) {
                _held = true;
                unawaited(_start());
              }
            },
            onLongPressEnd: (_) {
              if (_held) _stop();
            },
            child: Container(
              width: 48,
              height: 48,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                borderRadius: AppDesign.radius,
                color: active ? palette.amber : null,
              ),
              child: _busy
                  ? SizedBox.square(
                      dimension: 18,
                      child: CircularProgressIndicator(
                        strokeWidth: 2,
                        color: active ? palette.page : palette.accent,
                      ),
                    )
                  : Icon(
                      _failed
                          ? Icons.warning_amber_rounded
                          : Icons.headphones,
                      color: active
                          ? palette.page
                          : _failed
                          ? palette.amber
                          : canTap
                          ? palette.text
                          : palette.mutedText,
                      size: AppDesign.iconSize,
                    ),
            ),
          ),
        ),
      ),
    );
  }
}
