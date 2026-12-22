import '../osc.dart';
import 'client.dart';

extension XairGroups on XairProbe {
  Future<void> groupsPass() async {
    await check('Groups coverage', () async {
      throw Blocked('No groups checks written yet');
    });
  }
}
