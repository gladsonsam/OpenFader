import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';

/// The system could not show its file dialog, or not use the choice in it.
class FileDialogException extends StateError {
  FileDialogException(super.message);
}

/// Shows a dialog of the system that asks for a file to open.
Future<T> openDialog<T>(Future<T> Function() show) => _dialog(
  show,
  closed: 'The open dialog could not be opened.',
  failed: 'The file could not be read.',
);

/// Shows a dialog of the system that asks where to save.
Future<T> saveDialog<T>(Future<T> Function() show) => _dialog(
  show,
  closed: 'The save dialog could not be opened.',
  failed: 'The file could not be saved.',
);

/// What the dialog on Android reports after something was chosen in it.
const _chosen = {
  'Error while saving file',
  'file_picker_error',
  'unknown_activity',
  'unknown_path',
};

Future<T> _dialog<T>(
  Future<T> Function() show, {
  required String closed,
  required String failed,
}) async {
  try {
    return await show();
  } on FileSystemException {
    // Written or read by the dialog itself, so it was open. The reason, such
    // as a full disk, is in the error.
    rethrow;
  } on IllegalCharacterInFileNameException {
    throw FileDialogException(failed);
  } on PlatformException catch (error) {
    throw FileDialogException(_chosen.contains(error.code) ? failed : closed);
  } catch (_) {
    throw FileDialogException(closed);
  }
}
