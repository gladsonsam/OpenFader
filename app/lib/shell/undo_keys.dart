import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../state/app_store.dart';

/// Takes back the last change of the mix, and says so when that did not work.
Future<void> undoMixChange(AppStore store) async {
  final error = await store.undoChange();
  if (error != null) store.showControlNotice(error);
}

/// Ctrl+Z and Cmd+Z, wherever the mix is on the screen. A text field and the
/// layout editor have their own.
class UndoKeys {
  final AppStore store;

  /// Whether the mix can be changed where the app is now.
  final bool Function() allowed;
  UndoKeys(this.store, {required this.allowed}) {
    HardwareKeyboard.instance.addHandler(_key);
  }

  bool _key(KeyEvent event) {
    final keyboard = HardwareKeyboard.instance;
    if (event is! KeyDownEvent ||
        event.synthesized ||
        event.logicalKey != LogicalKeyboardKey.keyZ ||
        !(keyboard.isControlPressed || keyboard.isMetaPressed) ||
        keyboard.isAltPressed ||
        keyboard.isShiftPressed ||
        FocusManager.instance.primaryFocus?.context
                ?.findAncestorWidgetOfExactType<EditableText>() !=
            null ||
        !allowed()) {
      return false;
    }
    undoMixChange(store);
    return true;
  }

  void dispose() => HardwareKeyboard.instance.removeHandler(_key);
}
