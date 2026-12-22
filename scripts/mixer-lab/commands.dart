// Engine commands the app has no builder for.
import 'dart:convert';

class LabCmds {
  static String sceneSave(int n, String name) =>
      jsonEncode({'cmd': 'scene_save', 'n': n, 'name': name});
  static String sceneRename(int n, String name) =>
      jsonEncode({'cmd': 'scene_rename', 'n': n, 'name': name});
  static String sceneDelete(int n) =>
      jsonEncode({'cmd': 'scene_delete', 'n': n});
  static String patchSet(
    int strip,
    String group,
    int index, {
    String target = '',
  }) => jsonEncode({
    'cmd': 'patch_set',
    'strip': strip,
    'group': group,
    'index': index,
    'target': target,
  });
}
