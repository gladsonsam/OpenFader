import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as path;
import 'package:share_plus/share_plus.dart';

import 'file_dialog.dart';
import 'scene_file.dart';

/// No writable handle to the original is kept.
class SceneFileSource {
  final SceneFileFormat format;
  final String name;
  final String text;
  final bool captured;

  const SceneFileSource._(this.format, this.name, this.text) : captured = false;

  SceneFileSource.currentMix(this.format, this.text)
    : name = 'Current mix.${format.extensions.first}',
      captured = true;

  static bool get usesShareSheet =>
      !kIsWeb && (Platform.isIOS || Platform.isAndroid);

  static Future<SceneFileSource?> pick(List<SceneFileFormat> formats) async {
    if (kIsWeb) {
      throw const SceneFileException('Open files in the local app.');
    }
    final extensions = {
      for (final format in formats)
        for (final ext in format.extensions) ext.toLowerCase(),
    };
    // Mobile providers may have no MIME type for a mixer extension.
    final file = await openDialog(
      () => FilePicker.pickFile(
        dialogTitle: 'Open scene or preset',
        type: usesShareSheet ? FileType.any : FileType.custom,
        allowedExtensions: usesShareSheet ? null : extensions.toList(),
      ),
    );
    if (file == null) return null;
    final extension = file.extension?.toLowerCase();
    final format = formats
        .where((f) => f.extensions.any((e) => e.toLowerCase() == extension))
        .singleOrNull;
    if (format == null) {
      throw SceneFileException('Choose a .${extensions.join(' or .')} file.');
    }
    const tooLarge = SceneFileException('This file is too large.');
    // length() may read the complete file when a provider has no metadata.
    // In that case rely on the bounded stream instead.
    if ((file.lengthSync() ?? 0) > format.maxBytes) throw tooLarge;
    final builder = BytesBuilder();
    await for (final chunk in file.readAsByteStream()) {
      if (builder.length + chunk.length > format.maxBytes) throw tooLarge;
      builder.add(chunk);
    }
    final bytes = builder.takeBytes();
    const unsupported = SceneFileException('Open a UTF-8 text copy.');
    if (bytes.contains(0)) throw unsupported;
    final bom =
        bytes.length >= 3 &&
        bytes[0] == 0xef &&
        bytes[1] == 0xbb &&
        bytes[2] == 0xbf;
    try {
      // utf8.decode consumes the first BOM. Retain it for exact export.
      final text = (bom ? '\ufeff' : '') + utf8.decode(bytes);
      return SceneFileSource._(format, path.basename(file.name), text);
    } on FormatException {
      throw unsupported;
    }
  }

  /// A cancelled picker or share sheet returns null. A successful share
  /// indicates handoff only, with no claim that the recipient stored it.
  Future<String?> exportCopy(String document, Rect anchor) async {
    final bytes = utf8.encode(document);
    if (bytes.isEmpty || bytes.length > format.maxBytes) {
      throw const SceneFileException('Invalid file size.');
    }
    final stem = path
        .basenameWithoutExtension(name)
        .replaceAll(RegExp(r'[\\/:*?"<>|\x00-\x1f]'), '_')
        .trim();
    final base = stem.isEmpty
        ? 'File'
        : String.fromCharCodes(stem.runes.take(45));
    final extension = path.extension(name);
    final title = captured ? base : '$base copy';
    String copyName(int i) => '$title${i == 1 ? '' : ' $i'}$extension';
    if (usesShareSheet) {
      final result = await SharePlus.instance.share(
        ShareParams(
          files: [XFile.fromData(bytes, mimeType: 'application/octet-stream')],
          fileNameOverrides: [copyName(1)],
          sharePositionOrigin: anchor,
        ),
      );
      if (result.status == ShareResultStatus.dismissed) return null;
      if (result.status != ShareResultStatus.success) {
        throw const SceneFileException('Sharing was not confirmed.');
      }
      // The share sheet may rename the copy at the destination.
      return 'Copy shared';
    }
    final directory = (await saveDialog(
      () => FilePicker.pickDirectory(dialogTitle: 'Save a copy in'),
    ))?.toFilePath();
    if (directory == null) return null;
    // Exclusive creation also protects against case-insensitive collisions.
    for (var i = 1; i <= 1000; i++) {
      final file = File(path.join(directory, copyName(i)));
      try {
        await file.create(exclusive: true);
      } on FileSystemException {
        if (await FileSystemEntity.type(file.path, followLinks: false) !=
            FileSystemEntityType.notFound) {
          continue;
        }
        rethrow;
      }
      try {
        await file.writeAsBytes(bytes, flush: true);
        if (!listEquals(bytes, await file.readAsBytes())) {
          throw const SceneFileException('Could not verify the saved copy.');
        }
        return 'Saved ${copyName(i)}';
      } catch (_) {
        if (await file.exists()) await file.delete();
        rethrow;
      }
    }
    throw const SceneFileException('Choose a different folder for the copy.');
  }
}
