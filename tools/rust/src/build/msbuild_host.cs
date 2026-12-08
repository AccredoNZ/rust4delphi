using System;
using System.Collections.Generic;
using System.IO;
using System.Web.Script.Serialization;
using Microsoft.Build.Evaluation;
using Microsoft.Build.Execution;
using Microsoft.Build.Framework;
using Microsoft.Build.Logging;

internal static class MsBuildHost
{
    public static int Main(string[] args)
    {
        if (args.Length != 5) { Console.Error.WriteLine("Expected project, platform, configuration, targets and metadata paths"); return 1; }
        try
        {
            using (var collection = new ProjectCollection())
            {
                var globals = new Dictionary<string, string>();
                globals["Platform"] = args[1];
                if (args[2].Length != 0) globals["Config"] = args[2];
                var project = new Project(args[0], globals, collection.DefaultToolsVersion, collection);
                project.Xml.AddImport(args[3]);
                project.ReevaluateIfNecessary();
                var instance = project.CreateProjectInstance();
                var parameters = new BuildParameters(collection);
                parameters.Loggers = new ILogger[] { new ConsoleLogger() };
                var request = new BuildRequestData(instance, new[] { "Build" }, null, BuildRequestDataFlags.ProvideProjectStateAfterBuild);
                var result = BuildManager.DefaultBuildManager.Build(parameters, request);
                if (result.OverallResult != BuildResultCode.Success) return 1;
                var metadata = new Dictionary<string, string>();
                metadata["Project"] = args[0];
                foreach (var name in new[] { "Config", "Platform", "MainSource", "FinalOutput", "DCC_ExeOutput", "DCC_DcuOutput", "DCC_UnitSearchPath", "DCC_Define", "DCC_UsePackage" })
                    metadata[name] = result.ProjectStateAfterBuild.GetPropertyValue(name);
                File.WriteAllText(args[4], new JavaScriptSerializer().Serialize(metadata));
            }
            return 0;
        }
        catch (Exception error) { Console.Error.WriteLine(error); return 1; }
    }
}
