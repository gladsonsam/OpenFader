import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' show WidgetsBinding;
import 'package:path_provider/path_provider.dart';
import 'package:share_plus/share_plus.dart';

/// The system could not show its file dialog or share sheet, or not use the
/// choice in it. Closing one is no error: that gives nothing, or false.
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

/// Asks where to save [bytes] and saves them. False when the person closed the
/// dialog. A browser asks nothing and downloads the file. A file that could not be written in full is removed again.
Future<bool> saveFileAs({
  required String title,
  required String name,
  required String mimeType,
  required Uint8List bytes,
}) async {
  final began = DateTime.now();
  try {
    final place = await saveDialog(
      () => FilePicker.saveFile(
        dialogTitle: title,
        fileName: name,
        mimeType: mimeType,
        bytes: bytes,
      ),
    );
    // A browser gives no place for a download.
    return kIsWeb || place != null;
  } on FileSystemException catch (error) {
    await _removePart(error.path, bytes, began);
    rethrow;
  }
}

/// Removes what a failed save has written: a file from this moment that holds
/// the beginning of [bytes] and nothing else.
Future<void> _removePart(String? place, Uint8List bytes, DateTime began) async {
  if (place == null) return;
  try {
    if (await FileSystemEntity.type(place, followLinks: false) !=
        FileSystemEntityType.file) {
      return;
    }
    final file = File(place);
    final found = await file.stat();
    // Some file systems keep the time in steps of two seconds.
    final since = began.subtract(const Duration(seconds: 2));
    if (found.size >= bytes.length || found.modified.isBefore(since)) return;
    final part = await file.readAsBytes();
    if (part.length < bytes.length &&
        listEquals(part, Uint8List.sublistView(bytes, 0, part.length))) {
      await file.delete();
    }
  } catch (_) {
    // The reason of the failed save says more.
  }
}

/// Hands a copy of [bytes] with [name] to the share sheet. False when the
/// person closed it.
Future<bool> shareBytes(
  Uint8List bytes, {
  required String name,
  String? mimeType,
  String? subject,
}) async {
  final file = File('${(await getTemporaryDirectory()).path}/$name');
  var shared = false;
  try {
    await file.writeAsBytes(bytes);
    return shared = await shareFiles([
      XFile(file.path, mimeType: mimeType),
    ], subject: subject);
  } finally {
    // The app that takes it can read it later.
    if (!shared) {
      try {
        await file.delete();
      } on FileSystemException {
        // The system empties this folder.
      }
    }
  }
}

/// Opens the share sheet. False when the person closed it. [anchor] is what it
/// points at on a tablet, otherwise the middle of the screen.
Future<bool> shareFiles(
  List<XFile> files, {
  List<String>? names,
  String? subject,
  Rect? anchor,
}) async {
  final view = WidgetsBinding.instance.platformDispatcher.views.first;
  final middle = (view.physicalSize / view.devicePixelRatio).center(
    Offset.zero,
  );
  final ShareResult result;
  try {
    result = await SharePlus.instance.share(
      ShareParams(
        files: files,
        fileNameOverrides: names,
        subject: subject,
        sharePositionOrigin: anchor ?? middle & const Size(1, 1),
      ),
    );
  } catch (_) {
    throw FileDialogException('The share sheet could not be opened.');
  }
  return switch (result.status) {
    ShareResultStatus.success => true,
    ShareResultStatus.dismissed => false,
    ShareResultStatus.unavailable => throw FileDialogException(
      'Sharing was not confirmed.',
    ),
  };
}

/// Linux says the same of a dialog that was closed and of one that never
/// opened. Nobody closes one this soon.
const _tooSoon = Duration(milliseconds: 300);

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
  final open = Stopwatch()..start();
  try {
    final chosen = await show();
    if (!kIsWeb &&
        Platform.isLinux &&
        (chosen == null || chosen is List && chosen.isEmpty) &&
        open.elapsed < _tooSoon) {
      throw FileDialogException(closed);
    }
    return chosen;
  } on FileDialogException {
    rethrow;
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
