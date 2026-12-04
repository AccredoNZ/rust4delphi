unit ProjectOptions;
interface
{$IFNDEF EXISTING_PROJECT}
  {$MESSAGE FATAL 'The project-defined EXISTING_PROJECT symbol is required'}
{$ENDIF}
{$IFOPT R-}
  {$MESSAGE FATAL 'The project range-checking setting is required'}
{$ENDIF}
{$IFOPT Q-}
  {$MESSAGE FATAL 'The project overflow-checking setting is required'}
{$ENDIF}
const
{$IFDEF PROJECT_DEBUG}
  ConfigurationName = 'Debug';
{$ELSE}
  {$IFNDEF PROJECT_RELEASE}
    {$MESSAGE FATAL 'A project configuration symbol is required'}
  {$ENDIF}
  ConfigurationName = 'Release';
{$ENDIF}
implementation
end.
