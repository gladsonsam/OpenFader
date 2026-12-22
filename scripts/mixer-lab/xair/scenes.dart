import '../osc.dart';
import 'client.dart';

extension XairScenes on XairProbe {
  Future<void> scenesPass() async {
    await check('Scenes coverage', () async {
      throw Blocked('No scenes checks written yet');
    });
  }
}
