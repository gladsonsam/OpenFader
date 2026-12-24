import 'package:file_picker/file_picker.dart';
import 'package:material_ui/material_ui.dart';

import '../core/file_dialog.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_parts.dart';

List<String> _own(PluginStore store) => [
  for (final folder in store.rack.folders ?? const [])
    if (folder.own) folder.path,
];

/// Asks for one more folder to look for plugins in, and looks there.
Future<void> addPluginFolder(BuildContext context, PluginStore store) async {
  final Uri? folder;
  try {
    folder = await openDialog(
      () => FilePicker.pickDirectory(dialogTitle: 'Choose plugin folder'),
    );
  } on FileDialogException catch (failure) {
    if (context.mounted) {
      showConsoleFeedback(context, failure.message, problem: true);
    }
    return;
  }
  if (folder == null || !context.mounted) return;
  final path = folder.toFilePath();
  final own = _own(store);
  if (own.contains(path)) return;
  await changePlugins(context, () => store.setFolders([...own, path]));
}

/// Where plugins are looked for.
Future<void> showPluginFolders(BuildContext context, PluginStore store) =>
    showConsoleDialog<void>(
      context,
      builder: (context) => ListenableBuilder(
        listenable: store,
        builder: (context, _) {
          final folders = store.rack.folders ?? const [];
          return PluginDialog(
            title: 'Plugin folders',
            busy: store.busy,
            keys: [
              ConsoleKey(
                label: 'Add folder',
                icon: Icons.add,
                expand: true,
                onPressed: () => addPluginFolder(context, store),
              ),
            ],
            child: ConsoleSections(
              children: [
                Expanded(
                  child: PluginList(
                    count: folders.length,
                    row: (context, index) {
                      final folder = folders[index];
                      return PluginRow(
                        child: Row(
                          spacing: AppDesign.spaceSm,
                          children: [
                            Expanded(
                              child: ConsoleText(
                                folder.path,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                            if (folder.own)
                              ConsoleIconButton(
                                label: 'Remove ${folder.path}',
                                onPressed: () => changePlugins(
                                  context,
                                  () => store.setFolders([
                                    for (final path in _own(store))
                                      if (path != folder.path) path,
                                  ]),
                                ),
                                child: const Icon(Icons.close),
                              ),
                          ],
                        ),
                      );
                    },
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );

/// The files that did not load as plugins, and why.
Future<void> showFailedPlugins(BuildContext context, PluginStore store) =>
    showConsoleDialog<void>(
      context,
      builder: (context) => ListenableBuilder(
        listenable: store,
        builder: (context, _) {
          final scan = store.rack.scan;
          return PluginDialog(
            title: 'Failed files',
            busy: scan.running,
            keys: [
              ConsoleKey(
                label: 'Try again',
                icon: Icons.refresh,
                expand: true,
                onPressed: scan.running || scan.failed.isEmpty
                    ? null
                    : () =>
                          changePlugins(context, () => store.scan(again: true)),
                unavailableReason: scan.running
                    ? 'OpenFader is looking for plugins.'
                    : 'No file has failed.',
              ),
            ],
            child: scan.failed.isEmpty
                ? ConsoleStatus(
                    label: scan.running ? 'Trying again' : 'No failed files',
                    icon: Icons.extension_outlined,
                    loading: scan.running,
                    framed: false,
                  )
                : ConsoleSections(
                    children: [
                      Expanded(
                        child: PluginList(
                          count: scan.failed.length,
                          row: (context, index) {
                            final file = scan.failed[index];
                            return PluginRow(
                              padding: AppDesign.panelPadding,
                              child: Column(
                                mainAxisSize: MainAxisSize.min,
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  PluginTitle(
                                    title: file.name,
                                    detail: file.reason,
                                    role: ConsoleTextRole.controlLabel,
                                    tone: ConsoleTextTone.warning,
                                  ),
                                  if (file.path.isNotEmpty)
                                    ConsoleText(
                                      file.path,
                                      role: ConsoleTextRole.caption,
                                      tone: ConsoleTextTone.muted,
                                      maxLines: 2,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                ],
                              ),
                            );
                          },
                        ),
                      ),
                    ],
                  ),
          );
        },
      ),
    );
