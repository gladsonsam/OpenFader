// Native ZIP bytes have their own storage. Never serialize a local scene into
// this directory or rebuild a native ZIP from its interpreted index.
import 'dart:io';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

import 'file_dialog.dart';

/// A show file that can be saved elsewhere.
class NativeFile {
  final String name;
  final Future<Uint8List> Function() read;
  const NativeFile(this.name, this.read);
  NativeFile._of(File file)
    : name = file.uri.pathSegments.last,
      read = file.readAsBytes;
}

class NativeArchiveFiles {
  static const maxBytes = 32 * 1024 * 1024;

  static Future<NativeFile?> latest() async {
    // A browser keeps none.
    if (kIsWeb) return null;
    final documents = await getApplicationDocumentsDirectory();
    final directory = Directory('${documents.path}/native_archives');
    if (!await directory.exists()) return null;
    final files = await directory
        .list()
        .where((entry) => entry is File && entry.path.endsWith('.zip'))
        .cast<File>()
        .toList();
    files.sort((a, b) => b.path.compareTo(a.path));
    final newest = files.firstOrNull;
    return newest == null ? null : NativeFile._of(newest);
  }

  static Future<Uint8List?> pick() async {
    final files = await openDialog(
      () => FilePicker.pickFiles(
        type: FileType.custom,
        allowedExtensions: ['zip'],
      ),
    );
    final file = files.firstOrNull;
    if (file == null) return null;
    if ((file.lengthSync() ?? 0) > maxBytes) {
      throw StateError('The file is too large.');
    }
    final builder = BytesBuilder(copy: false);
    await for (final chunk in file.readAsByteStream()) {
      if (builder.length + chunk.length > maxBytes) {
        throw StateError('The file is too large.');
      }
      builder.add(chunk);
    }
    final bytes = builder.takeBytes();
    return bytes;
  }

  /// Keeps the file on this device. A browser has it until the page is closed.
  static Future<NativeFile> preserve(
    List<dynamic> raw,
    bool Function() valid,
  ) async {
    if (raw.length > maxBytes ||
        raw.any((b) => b is! int || b < 0 || b > 255)) {
      throw StateError('The file could not be read.');
    }
    final bytes = Uint8List.fromList(raw.cast<int>());
    final stamp = DateTime.now().microsecondsSinceEpoch;
    if (kIsWeb) return NativeFile('show-$stamp.zip', () async => bytes);
    final documents = await getApplicationDocumentsDirectory();
    final directory = Directory('${documents.path}/native_archives');
    await directory.create(recursive: true);
    if (!valid()) throw StateError('The connection changed. Open the file again.');
    final temporary = File('${directory.path}/show-$stamp.zip.partial');
    final target = File('${directory.path}/show-$stamp.zip');
    var created = false;
    try {
      await temporary.create(exclusive: true);
      created = true;
      await temporary.writeAsBytes(bytes, flush: true);
      final readback = await temporary.readAsBytes();
      if (readback.length != bytes.length) {
        throw StateError('The file could not be saved correctly. Try again.');
      }
      for (var i = 0; i < bytes.length; i++) {
        if (readback[i] != bytes[i]) {
          throw StateError('The file could not be saved correctly. Try again.');
        }
      }
      if (!valid()) throw StateError('The connection changed. Open the file again.');
      return NativeFile._of(await temporary.rename(target.path));
    } finally {
      if (created && await temporary.exists()) await temporary.delete();
    }
  }

  /// False when the person closed the dialog.
  static Future<bool> save(NativeFile file) async => saveFileAs(
    title: 'Save mixer file',
    name: file.name,
    mimeType: 'application/zip',
    bytes: await file.read(),
  );
}
